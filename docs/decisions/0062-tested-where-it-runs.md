# 0062 — Tested where it runs

## Context

Until M19, the WebAssembly binding was tested only in Node. But the
module is meant for browsers, for WebKit inside native apps and for edge
runtimes, and an early adopter renders in a module Web Worker in the
browser and in a WKWebView on iOS and macOS. Node shares V8 with
Chromium but not its module loading, and it has none of Firefox's or
WebKit's engines. The Swift contract suite was a plain executable, so it
ran on macOS only. It was built for the iOS simulator but never run
there. Nobody had checked whether JavaScriptCore, as an app embeds it
through `JSContext`, can run WebAssembly at all.

## Decision

- **The JavaScript suites use no runtime's own API.** The contract checks
  and the cross-binding runner move to `crates/zmark-wasm/js-tests/`
  (`contract.mjs`, `cross.mjs`). They use no file system, network,
  timers or Node globals. Each driver loads and initializes the glue
  its own way and passes in the texts the suites need: the conformance
  packages and the case list. Every runtime below runs the same 74
  contract checks and the same 1,411 cases in four formats.
- **Browsers, through Playwright.** `tools/browser-tests/run.mjs` serves
  the glue, the suites and their inputs over local HTTP. It drives
  Chromium, Firefox and WebKit, and each engine loads the glue the way a
  page does: `init()` fetches the module next to `zmark.js`. The
  contract runs on the page and in a module Web Worker. The
  cross-binding suite runs in the worker, and `tools/cross_binding.py`
  compares its output with the core's, as it does for every binding.
  Playwright is an npm dependency pinned in that directory's lockfile.
  CI installs its browsers on Linux, and check.sh runs these suites on
  Linux.
- **Deno with no permissions.** `tools/deno-tests/run.mjs` writes the
  glue, the suites, the module's bytes and the inputs as plain ES
  modules. It runs them with `deno run --no-prompt` and no `--allow-*`
  flag, so an API that needs a permission throws instead. Before
  running, it checks that Deno reports no permission granted. This
  stands in for edge runtimes. The module starts no threads, so it needs
  none. Deno is pinned through its npm package, and check.sh runs it on
  every platform.
- **Apple platforms, under XCTest.** The Swift contract checks and the
  Swift cross-binding renderer move into a `ZMarkChecks` library. The
  `ZMarkContract` and `ZMarkCross` executables stay, so a Mac with only
  the Command Line Tools can still run them. The new `ZMarkTests` XCTest
  suite runs on macOS (`swift test`) and on the newest available iPhone
  simulator (`xcodebuild test`). It holds:
  - the Swift contract checks;
  - the WebAssembly binding in WKWebView. A `zmark:` URL scheme handler
    serves the same harness page the browsers load. The contract runs on
    the page and in a module Web Worker, and the cross-binding output
    must equal the Swift binding's, case by case and format by format;
  - a JavaScriptCore probe. A bare `JSContext` instantiates a minimal
    WebAssembly module and calls its export. The result is printed and
    asserted, so it answers the question for each platform the suite
    runs on.

  check.sh on macOS now needs Xcode, not only the Command Line Tools,
  because XCTest, WebKit and the simulator ship with Xcode. This amends
  decision 0033, which chose a plain executable because the Command
  Line Tools lack XCTest.
- **Native apps outside a web view use the Swift binding.** An app that
  renders in a WKWebView loads the WebAssembly module, which WebKit runs
  with the same output as everywhere else. An app that wants Markdown
  rendered in native code uses the Swift binding, whose output the
  cross-binding suite proves equal to the core's and to the WebAssembly
  build's. A `JSContext` is not a supported way to run zMark, even where
  the probe finds WebAssembly. On an iOS device, an app's own
  JavaScriptCore runs without the JIT, so the simulator, which runs on
  the Mac, cannot speak for the device.

## Consequences

- The module is proven in all three browser engines, in a worker as well
  as on the page, in WebKit as apps embed it on both Apple platforms,
  and in a runtime that grants nothing. A regression in any of them fails
  CI.
- The suites are written once. A new contract check runs in Node, in
  every browser, in Deno and in WKWebView without further work.
- CI's Linux job installs three browsers, and its macOS job runs the
  iOS simulator, so both jobs take longer.
- The JavaScriptCore answer is printed per platform in the test's
  output, and pinned on the platforms CI runs (see the amendment below).
  A device run stays manual, because CI has no iOS devices.

## Amendment (2026-12-05): the first macOS run

The first CI run of the suite (Xcode 26.6, the iOS 26.5 simulator on an
iPhone Air) answered the JavaScriptCore question: a bare `JSContext`
instantiates the probe module and returns `add(2, 3) = 5`, on macOS and
on the simulator. The probe now asserts that answer on both, so a change
fails CI. The decision stands: a `JSContext` stays unsupported, because
the device's JavaScriptCore runs without the JIT and no one tests it,
and apps outside a web view use the Swift binding.

The same run passed every WKWebView test on both platforms, but the
first one on the simulator took 274 of its 300 seconds: the simulator
booted as the tests began, and WebKit's first web content process sat
unresponsive for about four minutes. check.sh now boots the simulator
and waits for `simctl bootstatus` before it runs the tests.

## Amendment (2026-12-23): waiting until the simulator is quiet

The first WKWebView test still took 145 to 200 of its 300 seconds, and
timed out now and then. A probe on the CI runner showed why.
`simctl bootstatus` returns when the simulator can launch an app, 1 minute
43 seconds after the start, but one that starts for the first time, as
every one on a CI runner does, goes on with its first-start work: it
renders every widget, indexes, and fills its caches. More than 250
processes waited for the machine's three cores for the first four minutes,
and about 40 after ten. WebKit's web content and network processes waited
among them. On the same simulator once it was quiet, the test took one to
two seconds.

`scripts/ios-simulator.sh` now starts the simulator and, before the tests,
waits until at most four processes wait for each core, or fifteen minutes.
check.sh starts the simulator before it builds the XCFramework, so part of
that work passes during the builds. (Starting it earlier, before the Rust
tests, starved the tests that compare running times.) The test's limit stays at five minutes: it is there to catch
a page that never answers.
