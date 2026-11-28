# yuris-rs

A Rust reimplementation of the YU-RIS visual novel engine.

**Status:** early. The text VM can preview the opening of Erewhon. See [Milestones](#milestones).

yuris-rs contains engine code only. It ships no game data. To play, point it at
a copy of the game you own.

## Layout

| Crate | Role |
|---|---|
| `yuris-core` | YPF archives, YBN scripts, command tables, VM. Standard library only. |
| `yuris-cli` | Inspect, unpack, disassemble and run a text preview. |

Host crates for windows, rendering and audio arrive with milestone M3.

## YPF archives

```sh
cargo run --bin yuris -- ypf list archive.ypf
cargo run --bin yuris -- ypf extract archive.ypf output
cargo run --bin yuris -- ypf extract archive.ypf output --name 'folder\example.bin'
```

List prints tab-separated fields in archive order. Each line contains the
name, packed size, unpacked size, compressed flag, offset, name checksum and
entry checksum. Sizes and offsets are in bytes. Checksums are hexadecimal.
`--name` selects one case-sensitive Shift-JIS name in its original spelling.
Extraction creates new files and reports unsafe paths or existing destinations.
If an entry fails, files extracted earlier in the command stay in the output directory.
See the [YPF format notes](docs/formats/ypf.md) for version coverage.

## YBN scripts

```sh
cargo run --bin yuris -- ybn info ysbin/yst00000.ybn
cargo run --bin yuris -- ybn disasm ysbin --script yst00000.ybn
cargo run --bin yuris -- ybn disasm bn.ypf
```

Disassembly prints the script filename, instruction byte offset, source
line, command and arguments as tab-separated fields. The input supplies
`ysc.ybn` for command names and can supply `ysl.ybn` and `ysv.ybn` for
symbolic labels and variable slots. The reader decodes YSTB versions
247, 290, 481, 500 and 555.
See the [YBN format notes](docs/formats/ybn.md) for field and token coverage.

## Text preview

```sh
cargo run --release --bin yuris -- run game-data-dir --max-lines 20 --trace
```

Use the directory containing `pac/bn.ypf`. The preview prints up to 20 WORD
records by default. `--trace` adds executed instructions to stderr.
The runtime behavior and its current coverage are documented in the
[VM notes](docs/formats/vm.md).

Set `YURIS_EREWHON` to a local Erewhon data directory to enable the real-game
regression. The sample-root setting `YURIS_SAMPLES` is reserved for the other
titles' tests. Run `cargo test --test real_games -- --nocapture` to see results
or the skip message.

## Milestones

1. **M0 archives**: read YPF indexes and entries.
2. **M1 scripts**: decode YSTB, read YSCM command tables, disassemble.
3. **M2 text VM**: run a script in the terminal, print lines, take choices.
4. **M3 graphics**: backgrounds, sprites, text window, fonts.
5. **M4 audio**: music, voice, sound effects.
6. **M5 saves, menus, settings.**
7. **M6 a full playthrough** of a tested title, recorded in `docs/games/`.

## Documentation

- [`docs/formats/`](docs/formats/): file formats. Each claim is marked as
  observed, derived, or inferred.
- [`docs/games/`](docs/games/): tested titles, file hashes, results.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
