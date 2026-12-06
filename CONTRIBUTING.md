# Contributing

Thanks for your interest in Yuris-rs! Bug reports, game reports and pull requests
are all welcome.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

You don't need a game to run these, because the test fixtures are generated in
code. The real-game regression tests read local copies of the games and are
skipped unless `YURIS_SAMPLES` and `YURIS_EREWHON` are set.

Window tests use `yuris_desktop::testing::on_hidden_desktop` before opening
windows. Test builds check the actual GUI thread's desktop and panic before
window creation if it is `Default` or cannot be read. Use `testdesk.py` when
running the local Windows test suite.

## What doesn't belong here

Please don't add game files, extracted assets, decrypted scripts or download
links to the repository, issues or pull requests. Screenshots of Yuris-rs running
a game are fine as long as they aren't explicit.

## Pull requests

- Keep each pull request to one change, and include a test that fails without it.
- `yuris-core` uses only the standard library, contains no `unsafe` code and
  returns an error on malformed input. Please keep it that way.
- Engine behavior varies between YSTB versions, so say which ones you checked. In
  `docs/formats/`, mark each claim as observed, derived or inferred.
- Commit subjects follow Conventional Commits, for example
  `fix(graphics): ...`.

## Where to help

- Reports on games that aren't in `docs/games/`, especially ones with a YSTB
  version other than 247, 290, 481, 500 or 555.
- Anything listed under "Stubs and open checks" in
  [`docs/formats/graphics.md`](docs/formats/graphics.md).
- Support for other platforms. The desktop window currently runs only on Windows.
