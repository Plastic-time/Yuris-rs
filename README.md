<h1 align="center">yuris-rs</h1>

<p align="center">
  <a href="https://github.com/Plastic-time/yuris-rs/actions/workflows/ci.yml"><img src="https://github.com/Plastic-time/yuris-rs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.90%2B-orange" alt="Rust 1.90+">
</p>

<p align="center">English | <a href="README.zh-CN.md">简体中文</a></p>

**yuris-rs** reimplements the YU-RIS visual novel engine in Rust. It reads the
original archives and compiled scripts, runs them in its own virtual machine and
draws the result itself.

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/neko-nin.webp" alt="猫忍えくすはーと running in yuris-rs" width="100%"><br><sub>猫忍えくすはーと · YSTB 555</sub></td>
    <td align="center" width="50%"><img src="docs/images/drapri.webp" alt="竜姫ぐーたらいふ running in yuris-rs" width="100%"><br><sub>竜姫ぐーたらいふ · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/erewhon.webp" alt="Erewhon running in yuris-rs" width="100%"><br><sub>Erewhon · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/sacrifice-villains.webp" alt="SACRIFICE VILLAINS running in yuris-rs" width="100%"><br><sub>SACRIFICE VILLAINS · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/fraternite-hd.webp" alt="フラテルニテ HDリマスター running in yuris-rs" width="100%"><br><sub>フラテルニテ HDリマスター · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/four-leaf.webp" alt="Four-leaf running in yuris-rs" width="100%"><br><sub>Four-leaf · YSTB 247</sub></td>
  </tr>
</table>

<p align="center"><sub>Rendered by yuris-rs. The images belong to their respective owners.</sub></p>

The repository contains engine code only. It ships no game data. Point it at a
copy of the game you own.

> [!NOTE]
> This is an early version. All nine tested games go from the title screen into
> the story. Live sound is implemented on Windows and is being listened to.
> Movies do not play and saves do not work.
> It is not ready for a full playthrough. It is ready if you want to unpack
> archives, read scripts, follow the progress or help.

## What works

| Part | State | Notes |
|---|---|---|
| YPF archives | Works | List and extract |
| YBN scripts | Works | Disassembly for YSTB 247, 290, 481, 500 and 555 |
| Text mode | Works | Run the story in a terminal and type the number of a choice |
| Window | Preview | Windows, mouse, keyboard, 60 Hz pacing |
| Graphics | Partial | Backgrounds, sprites, transitions, masks, filters, 3D layers, text with outlines and shadows. Some rare operands are still stubs |
| Sound | Preview | Streaming WAV and Ogg Vorbis, five-version sound commands and queries, Windows live output and WAV export with `render --sound`. Volume, fades and resampling follow measurements of DirectSound; live output adds a limiter and soft cuts. Listening tests are under way |
| Movies | Not yet | |
| Saves, menus, settings | Not yet | |
| Other platforms | Not yet | Archives, scripts, text mode and headless rendering do not need the window. The preview window is Windows-only |

Image operations that are not finished are counted and listed at exit. Details
are in the [graphics notes](docs/formats/graphics.md#stubs-and-open-checks).

## Tested games

| Game | YSTB | Title | Story |
|---|---:|:---:|:---:|
| Four-leaf (2007) | 247 | yes | yes |
| えろげー！～Hもゲームも開発三昧～ (2010) | 290 | yes | yes |
| euphoria (2011) | 500 | yes | yes |
| Erewhon | 481 | yes | yes |
| Maggot baits (2015) | 481 | yes | yes |
| フラテルニテ HDリマスター (2019) | 481 | yes | yes |
| 猫忍えくすはーと (2017) | 555 | yes | yes |
| 竜姫ぐーたらいふ (2020) | 555 | yes | yes |
| SACRIFICE VILLAINS (2023) | 555 | yes | yes |

"Story" means that a headless render reaches line 500 with the first option taken
at every choice. No game has been played to the end. Six title screens have been
compared with the original engine pixel by pixel: five are identical, and in the
sixth three pixels differ by one level. Story frames have not been compared that
way. Some of these are adult games.
Files and hashes of the tested builds are in [`docs/games/`](docs/games/).

## Quick start

You need Rust 1.90 or newer.

```sh
git clone https://github.com/Plastic-time/yuris-rs
cd yuris-rs
cargo build --release
```

The game directory is the one that contains `pac/bn.ypf` or `pac/ysbin.ypf`.

```sh
# open a window (Windows)
cargo run --release --bin yuris -- play "game-dir"

# the same window with silent device output
cargo run --release --bin yuris -- play "game-dir" --mute

# read the story in a terminal
cargo run --release --bin yuris -- run "game-dir"

# look inside archives and scripts
cargo run --release --bin yuris -- ypf list "game-dir/pac/bn.ypf"
cargo run --release --bin yuris -- ybn disasm "game-dir/pac/bn.ypf"

# render one frame without a window
cargo run --release --bin yuris -- render "game-dir" --at title --out title.png

# the same, with the sound up to that frame as a WAV file
cargo run --release --bin yuris -- render "game-dir" --at line:30 --out scene.png --sound scene.wav
```

All commands are in [docs/cli.md](docs/cli.md).

## Layout

| Crate | Role |
|---|---|
| `yuris-core` | Archives, scripts, command tables, virtual machine. Standard library only, no `unsafe` |
| `yuris-host` | Image and audio decoding, layer composition, text drawing |
| `yuris-desktop` | Windows client windows, presentation and input |
| `yuris-cli` | The `yuris` command |

Formats and behaviour are documented: [YPF](docs/formats/ypf.md),
[YBN](docs/formats/ybn.md), [virtual machine](docs/formats/vm.md),
[graphics](docs/formats/graphics.md), [sound](docs/formats/sound.md),
[MATH3D](docs/formats/math3d.md). Each claim
is marked as observed, derived or inferred, with the versions it was checked on.

## Roadmap

- [x] M0 archives
- [x] M1 scripts
- [x] M2 text virtual machine
- [ ] M3 graphics and window (implemented, the window still needs hands-on testing)
- [ ] **M4 sound and movies** (live sound implemented and corrected after two listening rounds, more listening and movies remain)
- [ ] M5 saves, menus, settings
- [ ] M6 a full playthrough of one game

## Contributing

Reports from other games help most. If you own a YU-RIS game, run it and
[open an issue](https://github.com/Plastic-time/yuris-rs/issues/new/choose) that
says how far it gets. Screenshots help, but please no explicit
ones. Do not upload game files or download links. For code, see [CONTRIBUTING.md](CONTRIBUTING.md).

If this is useful to you, a star helps other people find it.

## Disclaimer

Unofficial. Not affiliated with the authors of YU-RIS or with any game company.
YU-RIS and the game titles belong to their owners.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
