# Contributing

Read `AGENTS.md` first: it describes architecture, conventions and security
rules.

## Workflow

1. Open an issue describing the change or bug (with OS, version, logs).
2. Branch from the main branch: `git switch -c feature/<name>`.
3. Keep changes small and focused. Add or update tests.
4. Run `cargo fmt --all`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`,
   `cargo test --workspace --all-features` (use `xvfb-run -a` on headless Linux),
   `cargo build --release --workspace`, and `cargo audit`. If you touch
   `crates/lrd-platform/src/windows.rs` or other Windows-only code, run the Windows
   CI jobs (or a local Windows build/test); a partial type check from Linux is
   `cargo check -p lrd-platform --target x86_64-pc-windows-msvc`.
5. Update documentation that the change affects (README table, USER_GUIDE,
   SECURITY, NETWORKING, TESTING, PERFORMANCE, CHANGELOG).
6. Commit with a clear message (e.g. `feat: …`, `fix: …`, `docs: …`,
   `test: …`) and push the branch.

## Licensing

`crates/lrd-gui` and the combined `lrd-desktop` binary are **GPL-3.0-only**
(`LICENSE`); the core crates and `lrd`/`lrdd` are **MIT** (`LICENSE-MIT`). New
dependencies must have GPL-3.0-compatible licenses; update
`THIRD_PARTY_LICENSES.md` (regenerate from `cargo metadata`) when the dependency
graph changes.

## Honesty rules

- Never document a feature as supported when only its interface exists.
- Never claim test results you did not observe. Distinguish unit, loopback,
  synthetic, real-LAN and real-hardware tests.
- Never invent benchmark numbers; record hardware, OS, network and method.

## Security-sensitive changes

Changes to `lrd-crypto`, `lrd-core::auth`, `lrd-core::host`, discovery
verification or file handling require:

- a test demonstrating the protection (negative cases too),
- an update to `SECURITY.md` if behaviour changes,
- no new cryptography: use existing crates (`ring`, `rustls`,
  `ed25519-dalek`, `argon2`).

## Code style

- `cargo fmt` formatting; clippy with default lints.
- Public items documented; no `unwrap()` on external input or network data.
- Keep platform APIs inside `lrd-platform`; keep protocol types in `lrd-proto`.
- User-visible strings through `i18n::tr` with both English and Persian entries.

## Commit and push

The connected repository is `Hesam-259/Local-Remote-Desktop`. Keep the working
branch strategy of the repository; do not force-push.
