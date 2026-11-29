# Contributing

Bug reports, game reports and pull requests are welcome.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

No game is needed for these. The fixtures are built in code. The real-game
regressions read local copies and skip themselves when `YURIS_SAMPLES` and
`YURIS_EREWHON` are not set.

## Please keep out of the repository

Game files, extracted assets, decrypted scripts and download links. This
applies to issues and pull requests too. Screenshots of yuris-rs running are
fine if they are not explicit.

## Pull requests

- One change per pull request, with a test that fails without it.
- `yuris-core` uses the standard library only, has no `unsafe`, and returns
  errors on malformed input.
- Behaviour differs between YSTB versions. Say which versions you checked. In
  `docs/formats/`, mark each claim as observed, derived or inferred.
- Commit subjects follow Conventional Commits, for example
  `fix(graphics): ...`.

## Useful places to help

- Reports for games that are not in `docs/games/`, above all YSTB versions
  other than 247, 290, 481, 500 and 555.
- Anything in the "Stubs and open checks" section of
  [`docs/formats/graphics.md`](docs/formats/graphics.md).
- Hosts for other platforms. The desktop window is Windows-only today.
