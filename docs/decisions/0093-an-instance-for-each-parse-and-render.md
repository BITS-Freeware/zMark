# 0093 — An instance for each parse and render

## Context

`Options` holds the registered extensions behind `Arc`s and is `Send`
and `Sync`, so one set of options may serve several threads, and
decision 0081 lets a render hook parse and render another document
with the options of the render it is in. The hooks take `&self`. An
extension that keeps something from one hook to the next kept it in
the registered object, behind a lock, and reset it in `begin_parse` or
`begin_render`. The lock keeps the memory sound; it does not keep the
documents apart. A review of the code added since M20 found this in
four places, each confirmed with a test:

- **Footnotes.** The definitions a render had collected were in the
  extension. Four threads rendering with one `Options` put another
  document's notes into 6,411 of 8,000 outputs, so a service that
  shares its options showed one user's text to another. A document
  rendered inside a hook ran `begin_render` on the outer one's state:
  the outer notes vanished and the section closed twice. The
  `id_prefix` written was that of the latest parse, whichever options
  the render was given.
- **WebAssembly components.** The component instance of the current
  parse was in the extension, so a second parse replaced the first
  one's instance, and its state with it, in the middle of the document.
- **Host extensions.** Line ids, by which the bindings key a line they
  have already converted, repeated across parses that overlapped, so a
  hook could get the text of another document's line.
- **Errors.** The first error waited on the extension until the host
  took it, and every hook of every document declined until then. A
  document could report another's failure, or lose the extension's
  effects without a word.

The alternatives: documenting that options serve one document at a time
would leave the leak to everyone who misses the sentence, and rule out
the nested render the API offers. Keying state by thread fails the
nested case. Passing a context to every hook would change the signature
of each of them, for the few extensions that keep state.

## Decision

- **`Extension::parse_instance` and `Extension::render_instance`** make
  an extension for one parse or one render. The engine asks each
  registered extension at the start, calls every hook of that run on
  the instance where there is one, and drops it at the end. Both
  answer `None` by default, and the registered extension is called as
  before, which is right for one that keeps nothing between hooks. The
  other hooks and their signatures do not change.
- **A render instance gets the option values** of the options the
  render was given. A render no longer reads what a parse left behind.
- **An instance declares what its extension declares.** The
  declarations are read once per `Options` (decision 0084), from the
  registered extension.
- **Footnotes** answer with a render instance; their parse hooks keep
  nothing.
- **A WebAssembly extension** answers with both. The component is
  compiled once and shared; each parse starts a component instance of
  its own, and each render starts one at its first `render` call. A
  component's `render` therefore no longer sees memory its parse
  hooks wrote. It never could rely on it: any parse in between
  replaced the instance, and an update leaves a document that no one
  parse made. What `render` needs travels in the node's attributes.
- **A host extension** answers with both. The callbacks and the context
  pointer are shared, and state behind them is the host's to keep
  apart; the header, the guide and the bindings say so. Line ids come
  from one counter for the extension's lifetime.
- **A failure ends with its run.** The instance that failed declines
  for the rest of its parse or render; the next one starts afresh. The
  first error waits on the instance and on the extension it was made
  from, so `take_error` on a registered extension works as before.
- **The bindings read each call's own errors.** A call into the FFI
  layer works with instances made for that call (`Options::for_call`),
  parses and renders with instances of those, and drains the call's.
  A highlighter answers `CodeHighlighter::instance` for the same
  reason.
- **An incremental update** runs its passes on the instance that parsed
  the window.

## Consequences

- One `Options` serves any number of threads and nested renders, and
  each document gets the output, the problems, and the line ids it
  gets alone. `shared_options.rs` in `zmark-ext` and `zmark-ffi`,
  `run_instances.rs` in `zmark-core` and the adapter's tests hold this
  for every built-in, a component, and host extensions.
- The options are copied for a run that has an instance: a vector of
  `Arc`s and the option values. Runs without one borrow them, so
  CommonMark and GFM allocate nothing new.
- An extension of someone else's that keeps state in the registered
  object still compiles and still shares it. The trait's documentation
  and the guide now say where state belongs.
- The C ABI, the JavaScript, Python and Swift APIs, and the package
  format's WIT world do not change.
