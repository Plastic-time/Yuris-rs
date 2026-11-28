# Repository Guidelines

yuris-rs is a clean-room Rust reimplementation of the YU-RIS engine.

## Rules

- Never commit game files, extracted assets, decrypted scripts, or screenshots of
  game content. Tests use small synthetic fixtures built in code.
- Do not copy code from GPL or license-incompatible projects (including
  MeguLit's `yuris.cjs`). They may be run as black-box oracles to compare outputs.
- `yuris-core` depends on the standard library only. Media decoding, windows,
  GPU and audio go into host crates.
- No `unsafe`. Parse with explicit bounds checks and return typed errors; never
  panic on malformed input.
- Format docs in `docs/formats/` mark each claim as observed (seen in files),
  derived (follows from observed facts), or inferred (a guess to verify).
- `docs/games/<title>.md` records the tested build: file names, sizes, SHA-256,
  and what works.

## Checks

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`

Use Conventional Commit subjects.
