# 0053 — The MSRV applies to the libraries; the sandbox follows wasmtime

## Context

Decision 0007 sets the minimum supported Rust version to 1.85.0 and
has a CI job build the workspace with it. Updating wasmtime from 50 to
51 showed that the job had never tested 1.85.0. `rust-toolchain.toml`
pins `stable`, and a toolchain file overrides `rustup default`, so the
job's `cargo build --workspace` ran on stable.

Built with a real 1.85.0, the workspace failed in two ways:

- `zmark-ext-loader` used five `let` chains, which became stable in
  Rust 1.88.
- wasmtime, behind the loader's `sandbox` feature that the CLI turns
  on, requires Rust 1.97 through its cranelift crates. That is true of
  wasmtime 50.0.2, the version on `main`, as well as 51.

wasmtime supports only recent Rust releases, and holding it back to
keep an old compiler working would hold back the security fixes of
the component that runs untrusted code.

## Decision

- The MSRV of 1.85.0 applies to every library crate and binding: the
  core, the built-ins, the loader without its `sandbox` feature, the
  HTML, JSON and mdast exports, incremental updates, and the C,
  Python and wasm bindings. The five `let` chains are rewritten as
  nested `if let`s.
- The loader's `sandbox` feature and the CLI, which enables it,
  follow wasmtime's minimum Rust version, currently 1.97. The CLI
  states it in its own `rust-version`.
- The MSRV job runs `cargo +1.85.0 build --workspace --exclude
  zmark-cli`, so the toolchain file cannot override it. The stable
  jobs build the CLI.
- wasmtime moves to 51.

## Consequences

- The MSRV job now fails when library code uses a newer language
  feature, which is what decision 0007 intended.
- A user who builds the CLI or enables the sandbox needs a recent
  stable Rust. When a wasmtime update raises its minimum, the CLI's
  `rust-version` moves with it in the same change.
- Raising the library MSRV still takes a decision record, as 0007
  says.
