# yuris-rs

A Rust reimplementation of the YU-RIS visual novel engine.

**Status:** early. Nothing runs a game yet. See [Milestones](#milestones).

yuris-rs contains engine code only. It ships no game data. To play, point it at
a copy of the game you own.

## Layout

| Crate | Role |
|---|---|
| `yuris-core` | YPF archives, YBN scripts, command tables, VM. Standard library only. |
| `yuris-cli` | `yuris` command: inspect, unpack, disassemble, trace. |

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
