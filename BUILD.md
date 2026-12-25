# Build instructions

## Requirements

- Rust stable (tested with 1.100 and in CI with current stable) via
  [rustup](https://rustup.rs). Components `rustfmt` and `clippy` are used by CI.
- A C compiler (`cc`/`gcc`) and `make` (needed by the `ring` crate).
- Linux runtime/UI libraries used by Slint's X11 backend and font rendering:
  `libxkbcommon0`, `libxkbcommon-x11-0`, `libx11-6`, `libxcb1`, `libfontconfig1`.
  No GTK or Qt development packages are required.
- Windows builds need the MSVC toolchain (Visual Studio Build Tools, including
  the Windows SDK).
- Optional packaging tools: `dpkg-deb` (`.deb`), `linuxdeploy` + `file` +
  `fuse`/`libfuse2` (AppImage; the AppImage tool is downloaded by the script if
  it is missing), `rpmbuild` from the `rpm` package (`rpm-build` on Fedora),
  Inno Setup 6 (`ISCC.exe`) on Windows.

## Build

```bash
cargo build --release --workspace
```

Binaries:

- `target/release/lrd-desktop` — Slint graphical application (primary product)
- `target/release/lrd` — controller command-line client
- `target/release/lrdd` — headless host agent

On Windows: `target\release\lrd-desktop.exe`, `lrd.exe`, `lrdd.exe`.

## Test and lint

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features      # needs a display for GUI smoke and X11 tests
xvfb-run -a cargo test --workspace --all-features   # headless Linux
cargo audit                                # needs cargo-audit installed
```

`cargo test --workspace --all-features` runs **80 tests** (unit tests in every
crate, 17 loopback QUIC/TLS integration tests in
`crates/lrd-core/tests/integration.rs`, CLI tests, X11 backend tests and the
GUI smoke test). The GUI smoke test opens a real Slint window and needs
`DISPLAY`; the X11 backend tests also need a display. Without a display those
tests print a skip message and return early. Integration tests use the
synthetic capture backend and loopback networking; see `TESTING.md` for the
exact list of what is and is not covered.

## Windows type check from Linux

```bash
rustup target add x86_64-pc-windows-msvc
cargo check -p lrd-platform --target x86_64-pc-windows-msvc
```

The whole workspace can be type-checked for the Windows target, but `ring`
runs a C build script and needs a Windows C toolchain (`cl.exe`/`lib.exe`).
Without that toolchain, run the full build and tests on Windows or in the
`windows-checks` / `windows-packages` CI jobs, which run on `windows-latest`.

## Packages

```bash
./packaging/linux/build-deb.sh
./packaging/linux/build-appimage.sh
./packaging/linux/build-rpm.sh
# On Windows, after cargo build --release --workspace:
./packaging/windows/build-portable.ps1
iscc packaging\windows\lrd.iss
```

Set `LRD_SKIP_BUILD=1` to reuse existing release binaries. Outputs go to
`packaging/out/`. See `docs/PACKAGING.md`.

## Development tips

- `LRD_VERBOSE=1` prints host capture/adaptation and client decode diagnostics.
- `--config-dir DIR` isolates configuration, history and logs for testing.
- `cargo run -p lrdd -- --synthetic 1280x720 --approve-all` runs a host without
  any display (clearly labelled synthetic).
- `cargo run -p lrd-desktop -- --no-tray --scenario smoke --config-dir DIR`
  drives the real UI handlers headlessly under X11/Xvfb.
- `cargo run -p lrd -- diagnostics` checks platform detection, monitors,
  capture, clipboard, codec self-test and port availability.

## Build troubleshooting

- `ring` build failure: install `gcc`/`clang` and `make` (on Windows: Visual
  Studio Build Tools). `cmake`/`nasm` are not required with the `ring` provider.
- Linux window creation fails with "Failed to open connection to X server":
  start an X11 session or run under `xvfb-run -a`.
- Offline build: run `cargo fetch` once while online; afterwards
  `cargo build --offline` works (the runtime application never uses the
  internet).
