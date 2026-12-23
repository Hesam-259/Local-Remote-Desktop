# Build instructions

## Requirements

- Rust stable (tested with 1.100.1) via [rustup](https://rustup.rs)
- A C compiler (`cc`/`gcc`) and `make` (needed by the `ring` crate)
- No X11/Wayland/GTK development packages are required for the current
  headless build (X11 is spoken directly in Rust)
- Windows builds need the MSVC toolchain (Visual Studio Build Tools)

## Build

```bash
cargo build --release --workspace
```

Binaries:

- `target/release/lrdd` — host agent
- `target/release/lrd` — controller CLI

On Windows: `target\release\lrdd.exe`, `target\release\lrd.exe`.

## Test

```bash
cargo test --workspace
```

51 tests: unit tests in every crate plus 12 loopback integration tests that
start a real host and controller (`crates/lrd-core/tests/integration.rs`).
Integration tests use the synthetic capture backend and need no display server.

## Windows type check from Linux

```bash
rustup target add x86_64-pc-windows-msvc
cargo check -p lrd-platform --target x86_64-pc-windows-msvc
```

The full workspace needs a Windows C toolchain because of `ring`, so a full
Windows build must run on Windows (or CI with the MSVC toolchain).

## Development tips

- `LRD_VERBOSE=1` prints host capture/adaptation and client decode diagnostics.
- `--config-dir DIR` isolates configuration, history and logs for testing.
- `cargo run -p lrdd -- --synthetic 1280x720 --approve-all` runs a host without
  any display (clearly labelled synthetic).
- `cargo run -p lrd -- diagnostics` checks platform detection, monitors,
  capture, clipboard, codec self-test and port availability.

## Build troubleshooting

- `ring` build failure: install `gcc`/`clang` and `make` (on Windows: Visual
  Studio Build Tools). `cmake`/`nasm` are not required with the `ring` provider.
- Offline build: run `cargo fetch` once while online; afterwards
  `cargo build --offline` works (the runtime application never uses the
  internet).
