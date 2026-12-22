<h1 align="center">Yuris-rs</h1>

<p align="center">
  <a href="https://github.com/Plastic-time/Yuris-rs/actions/workflows/ci.yml"><img src="https://github.com/Plastic-time/Yuris-rs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.90%2B-orange" alt="Rust 1.90+">
</p>

<p align="center">English | <a href="README.zh-CN.md">简体中文</a></p>

**Yuris-rs** is a Rust reimplementation of the YU-RIS visual novel engine. It
loads a game's original archives and compiled scripts, runs them on its own
virtual machine, and handles the drawing and sound itself.

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/neko-nin.webp" alt="猫忍えくすはーと running in Yuris-rs" width="100%"><br><sub>猫忍えくすはーと · YSTB 555</sub></td>
    <td align="center" width="50%"><img src="docs/images/drapri.webp" alt="竜姫ぐーたらいふ running in Yuris-rs" width="100%"><br><sub>竜姫ぐーたらいふ · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/erewhon.webp" alt="Erewhon running in Yuris-rs" width="100%"><br><sub>Erewhon · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/sacrifice-villains.webp" alt="SACRIFICE VILLAINS running in Yuris-rs" width="100%"><br><sub>SACRIFICE VILLAINS · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/fraternite-hd.webp" alt="フラテルニテ HDリマスター running in Yuris-rs" width="100%"><br><sub>フラテルニテ HDリマスター · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/four-leaf.webp" alt="Four-leaf running in Yuris-rs" width="100%"><br><sub>Four-leaf · YSTB 247</sub></td>
  </tr>
</table>

<p align="center"><sub>Rendered by Yuris-rs. All artwork belongs to its respective owners.</sub></p>

This repository contains only the engine and ships no game data. To use it, you
need your own copy of a game.

> [!NOTE]
> All nine games we test are playable in a window on Windows. In each of them, a
> test script has saved, loaded, changed settings, reached an ending and returned
> to the title screen. Nobody has played one through by hand yet, so sound, movies
> and controls still need human ears and hands. There are no prebuilt downloads;
> you build it yourself.

## What works

| Area | Status | Notes |
|---|---|---|
| Playing in a window | Works on Windows | Mouse and keyboard, full screen, message history, auto mode and skipping |
| Saves and settings | Works | Saving and loading through each game's own screens, including quick saves and autosaves, with thumbnails. See [save records](docs/formats/save.md) |
| Graphics | Works, with small gaps | Backgrounds, sprites, transitions, masks, filters, 3D layers, and text with outlines and shadows. A few rarely used operands are still stubs |
| Sound | Works on Windows | WAV and Ogg Vorbis, with volume, fades and resampling matched to measurements of DirectSound. Still being checked by ear |
| Movies | Works on Windows | MPEG-1 and WMV/WMA with picture and sound. MPEG-2 is not supported |
| YMV animations | Works | The frame-by-frame animations of YSTB 481, 500 and 555 |
| Menus and links | Partial | Web pages and the game's own folders open. Other programs a game tries to start are never run. See [menus](docs/formats/menus.md) and [file actions](docs/formats/vm.md#file-actions) |
| Text mode | Works | Plays the story in a terminal; type a number to make a choice |
| Archives and scripts | Works | Lists and extracts YPF archives, disassembles YBN scripts of YSTB 247, 290, 481, 500 and 555 |
| Other platforms | No window yet | Archives, scripts, text mode and headless rendering don't depend on Windows |

Unfinished image operations are counted and listed when the program exits. See
the [graphics notes](docs/formats/graphics.md#stubs-and-open-checks) for details.

## Tested games

| Game | YSTB | Save and load | Ending |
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

"Ending" means that a test script reached one ending in the window, mostly by
skipping, and came back to the title screen. Every option of every choice in all
nine games has also been taken at least once without a window. Some of these games
are for adults only. The files and hashes of the tested builds are listed in
[`docs/games/`](docs/games/).

### Compared with the original engine

竜姫ぐーたらいふ has been compared along one route, from startup to the last
dialogue pause before its ending. Both engines got the same clock and the same
input. After the first 2600 pauses, the comparison continued in segments from
saves written by the original.

- Script position, timing, text and the sampled variables match at all 5355 pauses.
- The frames match pixel for pixel, except for 25 with barely visible differences:
  at most 159 pixels, each off by one level per channel.
- After the ending, both engines left the same save files, equal once decoded
  except for one save time.
- At the places we tried, a save made by either engine loads in the other.

[`docs/games/drapri.md`](docs/games/drapri.md) has the details and what is still
unchecked, such as the sound that reaches the device. The other eight games have
not been compared line by line. For six games, the title screen was compared: five
match exactly, and the sixth has three pixels off by one level.

### Trying another game

Builds of YU-RIS can share a YSTB number and still differ. A game whose command
table has another size than the tested games of its version is refused. Keep the
game's `.exe` in its folder: Yuris-rs reads it, without running it, to tell which
build it is.

## Quick start

You'll need Rust 1.90 or newer.

```sh
git clone https://github.com/Plastic-time/Yuris-rs
cd Yuris-rs
cargo build --release
```

Below, `game-dir` is the folder that contains `pac/bn.ypf` or `pac/ysbin.ypf`.
Saves normally go to `game-dir/save`, the folder the original uses too. To keep
them apart, set the environment variable `YURIS_SAVE_DIR` to another folder.

```sh
# play in a window (Windows)
cargo run --release --bin yuris -- play "game-dir"

# play in a window, muted
cargo run --release --bin yuris -- play "game-dir" --mute

# read the story in a terminal
cargo run --release --bin yuris -- run "game-dir"

# look inside archives and scripts
cargo run --release --bin yuris -- ypf list "game-dir/pac/bn.ypf"
cargo run --release --bin yuris -- ybn disasm "game-dir/pac/bn.ypf"

# render one frame without a window
cargo run --release --bin yuris -- render "game-dir" --at title --out title.png

# render a frame and save the sound leading up to it as a WAV file
cargo run --release --bin yuris -- render "game-dir" --at line:30 --out scene.png --sound scene.wav
```

See [docs/cli.md](docs/cli.md) for every command, including `--save-engine` for
games that keep their saves outside the game folder.

## Layout

| Crate | Role |
|---|---|
| `yuris-core` | Archives, scripts, command tables and the virtual machine. Standard library only, no `unsafe` |
| `yuris-host` | Image and audio decoding, layer compositing and text rendering |
| `yuris-desktop` | Windows windowing, presentation and input |
| `yuris-cli` | The `yuris` command |

The formats and the engine's behavior are documented in detail:
[YPF](docs/formats/ypf.md), [YBN](docs/formats/ybn.md), the
[virtual machine](docs/formats/vm.md), [graphics](docs/formats/graphics.md),
[sound](docs/formats/sound.md), [YMV](docs/formats/ymv.md) and
[MATH3D](docs/formats/math3d.md). Every claim is marked as observed, derived or
inferred, along with the versions it was checked against.

The [coverage table](docs/coverage.md) lists, for every command and operand, how
the engine handles it and how far it has been compared with the original engine.

## Roadmap

- [x] M0 archives
- [x] M1 scripts
- [x] M2 text virtual machine
- [x] M3 graphics and window
- [x] M4 sound and movies (listening tests are still going on)
- [x] M5 saves, menus and settings
- [ ] **M6 a full playthrough of one game by hand**

## Contributing

What helps most is hearing how other games do. If you own a YU-RIS game, try it
and [open an issue](https://github.com/Plastic-time/Yuris-rs/issues/new/choose)
to tell us how far it gets. Screenshots are welcome as long as they aren't
explicit. Please don't upload game files or post download links. If you'd like to
work on the code, see [CONTRIBUTING.md](CONTRIBUTING.md).

If you find this project useful, a star helps others discover it.

## Disclaimer

This is an unofficial project and is not affiliated with the authors of YU-RIS or
any game company. YU-RIS and all game titles belong to their respective owners.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
