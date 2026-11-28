# yuris-rs

A Rust reimplementation of the YU-RIS visual novel engine.

The text VM runs compiled scripts and accepts terminal choices. See [Milestones](#milestones).

yuris-rs contains engine code only. It ships no game data. To play, point it at
a copy of the game you own.

## Layout

| Crate | Role |
|---|---|
| `yuris-core` | YPF archives, YBN scripts, command tables, VM. Standard library only. |
| `yuris-cli` | Inspect, unpack, disassemble, replay scripts and open the desktop preview. |
| `yuris-host` | Image decoding, layer composition and font rasterization. |
| `yuris-desktop` | Windows client windows, presentation and input. |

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

## Text mode

```sh
cargo run --release --bin yuris -- run game-data-dir
cargo run --release --bin yuris -- run game-data-dir --choices 1,2,1 --max-lines 20
```

Use the directory containing `pac/bn.ypf` or `pac/ysbin.ypf`.
Dialogue goes to stdout. Choices, the coverage summary and the stop reason go to stderr.
Enter the number of an option or pass a comma-separated replay sequence.
Use `--max-lines` to stop after a fixed number of dialogue records.
A run fails as stuck after 60 million instructions without dialogue or a
choice; `--idle-limit N` changes that bound.
`--trace` also writes each executed instruction to stderr.
[Current VM coverage](docs/formats/vm.md)

## Windows desktop preview

```powershell
cargo run --release --bin yuris -- play 'game-data-dir'
```

Open the directory containing `pac/bn.ypf` or `pac/ysbin.ypf`.
The preview runs the game's title and dialogue scripts with a real clock,
mouse and keyboard. `--font-substitute requested=installed` overrides the
installed font selected for a requested face.
[Desktop graphics coverage](docs/formats/graphics.md#windows-desktop)

## Headless frames

```sh
cargo run --release --bin yuris -- render game-data-dir --at title --out title.png
cargo run --release --bin yuris -- render game-data-dir --at line:1 --out line-1.png
cargo run --release --bin yuris -- render game-data-dir --at frame:20 --out frame-20.png
```

Frame numbers start at 1 and count completed virtual scheduling rounds.
The round in which the script ends is the last one.
Use `--choices 1,2,1` to replay choices and `--font-substitute requested=installed` to choose a different installed face explicitly. The renderer prints the resolved faces and any stubbed graphics operands to stderr.
[Graphics coverage](docs/formats/graphics.md)

Set `YURIS_EREWHON` to a local Erewhon data directory. Set `YURIS_SAMPLES`
to the local root of the eight sample installations. Run
`cargo test --release --test real_games -- --nocapture` to see the optional
game regressions or their skip messages.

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
