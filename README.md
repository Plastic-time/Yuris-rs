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
> Yuris-rs is at an early stage. All nine games we test get from the title screen
> into the story, and sound plays on Windows, though it is still being checked by
> ear. YMV animations work, and movies play on Windows. Full game saves don't work yet, so it
> isn't ready for a full playthrough. It is ready if you want to unpack archives, read scripts,
> follow along or help out.

## What works

| Area | Status | Notes |
|---|---|---|
| YPF archives | Works | Listing and extraction |
| YBN scripts | Works | Disassembly for YSTB 247, 290, 481, 500 and 555 |
| Text mode | Works | Plays the story in a terminal; type a number to make a choice. Ordinary 481/555 variables retain updates across calls and tasks |
| Window | Preview | Windows only, with mouse and keyboard input and 60 Hz pacing. Fonts are listed under their Japanese names, so the games find them on a Windows in another language too |
| Graphics | Partial | Backgrounds, sprites, transitions, masks, filters, 3D layers, and text with outlines and shadows. A few rarely used operands are still stubs |
| Sound | Preview | Streams WAV and Ogg Vorbis, covers the sound commands and queries of all five YSTB versions, plays live on Windows and exports WAV with `render --sound`. Volume, fades and resampling match measurements of DirectSound; live playback also has a limiter and softens abrupt cuts. Still being checked by ear |
| YMV animations | Works | The frame-by-frame animations of YSTB 481, 500 and 555. Only the frames the script shows are decoded |
| Movies | Preview | Windows plays MPEG-1 and WMV/WMA files with picture and sound, above the game as the original shows them. Text mode and `render` follow the real running time. MPEG-2 is not supported. Not yet checked by ear and eye in the games |
| Saves, menus, settings | Partial | Desktop play uses `game-dir/save` for 247, 290, 500 and 481/555 mode 0. Windows modes 1..3 accept `--save-engine` to read save-directory identity from the selected original PE; `YURIS_SAVE_DIR` remains an explicit override. The 290 save-path getter uses its own slot. Variable FILE/MEM records, typed groups, kind2 LOAD flags and graphical CPU bitmap records, including the save thumbnails of all five versions, work within the [documented bounds](docs/formats/save.md). In 竜姫ぐーたらいふ, startup keeps each scenario's saved read flags and rewrites `kidoku.sd` with the same records as the original ([scenario tokenizer](docs/formats/vm.md#scenario-tokenizer)). FILEACT creates the save folder and copies and deletes saves inside it, as far as each version has those operands. In Windows desktop play, FILEACT EXEC opens web pages, including those given to Internet Explorer, and folders inside the game or save folder; plain bitmap exports support BMP, PNG, lossless WebP and JPEG encoded with the engine's libjpeg 6b settings, while other programs and EXEC2 remain stubs ([file actions](docs/formats/vm.md#file-actions)). Existing 290 saves tolerate nonzero unused index entries during rewriting. The 555 VM handles [menu definitions, bars, queued context menus, command events, the system-menu size-reset entry, scoped close routing, close mode conversion, default close-confirmation parameters, configured application captions and confirmation cursor recovery](docs/formats/menus.md). The 247 and 290 VMs handle menu definitions, queries, bars and command events. Four-leaf and えろげー！ read this menu state before acting on F1 to F10; like the originals, neither game turns its bar on. Runtime window titles and dialog text stop at the first NUL. Full game recovery, native frame equivalence, complete confirmation interaction and settings are unfinished |
| Other platforms | Not yet | Only the preview window is tied to Windows. Archives, scripts, text mode and headless rendering don't depend on it |

Unfinished image operations are counted and listed when the program exits. See
the [graphics notes](docs/formats/graphics.md#stubs-and-open-checks) for details.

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

"Story" means that a headless render reaches line 500 when it picks the first
option at every choice. Headless renders of all nine games have also reached an
ending, each along one path. No game has been played through by hand yet. Six title screens
have been compared pixel by pixel with the original engine: five match exactly,
and the sixth has three pixels that are off by one level. For 竜姫ぐーたらいふ,
both engines ran from startup on the same fixed clock and the same input. At
each of the first 2600 selected dialogue pauses, the script position, timing,
text and sampled variables match the original. These pauses run through the
opening movie and past the first choice, where the first option was picked.
Frames have been compared at all 2600 pauses: 2587 match pixel for pixel, and
the other 13 have at most 159 pixels off by one level. Device audio at those
pauses has not been compared. A save made by either engine at the
352nd pause loads in the other, and the next 21 pauses match. The same holds
for a save made after the first choice. Some of these games are for adults only. The files and hashes of the
tested builds are listed in [`docs/games/`](docs/games/).

In 竜姫ぐーたらいふ, both engines also loaded an autosave written by the original
at the 352nd pause and continued to pause 2700. They picked the first option at
the intervening choice. At pauses 2585–2700, the script position, timing, text
and sampled variables match. All 116 sampled frames match pixel for pixel.
Script positions and text at pauses 2585–2600 also match continuous play from startup.

Later continuations load saves written by the original engine: one at the
first choice, another that resumes at pause 2880, and ordinary saves made at
the end of later segments, from pause 3421 on. These runs reach pause 5355, the
last one before the ending of this route. Together, the save continuations cover
all 2771 selected pauses from 2585 to 5355. Script position, timing, text and
sampled variables match at every pause. Of the frames, 2759 match exactly in
RGB. The other 12 are approximate matches: one pixel differs in each, by at most
one level per channel. [`docs/games/drapri.md`](docs/games/drapri.md) lists them.
The last continuation also ran on through the ending song to the title screen.
Both engines left the same save files, equal once decoded except for one save time.
An approximate match requires all sampled state to agree and allows at most 159
differing pixels, with each channel off by at most one level. Overlapping
continuations agree in script position and text. Capture phases, complete layer
state and device audio remain unverified.

The 64-pause continuation from 3421 to 3484 also confirms the restored sepia
backgrounds at pauses 3474 and 3475 in a continuous original/VM comparison.
All 64 sampled frames match exactly in RGB, and their sampled state agrees.

Builds of YU-RIS can share a YSTB number and still differ. A game whose command
table has another size than the tested games of its version is refused.
Two builds of 555 differ in how they play a sound that is still fading out. Keep
the game's `.exe` in its folder: Yuris-rs reads it, without running it, to tell
which build it is.

The original engine of YSTB 500 switches its main thread to 24-bit floating-point
precision when it starts its default renderer. Yuris-rs rounds the decimals of
those scripts, coordinates and rotations the same way. Other versions keep 53 bits.

On x86 and x86-64, `MATH` uses hardware x87 instructions and retains the
wide result through integer conversion. Other platforms use a software
fallback. CRT exception paths remain incomplete; see [numerical behavior](docs/formats/math.md).

Windows 555 games use the local date and time for save timestamps.

## Quick start

You'll need Rust 1.90 or newer.

```sh
git clone https://github.com/Plastic-time/Yuris-rs
cd Yuris-rs
cargo build --release
```

Below, `game-dir` is the folder that contains `pac/bn.ypf` or `pac/ysbin.ypf`.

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

See [docs/cli.md](docs/cli.md) for every command.

Windows `oracle` replays also accept `--save-engine` for save-path identity.
Set `YURIS_SAVE_DIR` to the replay's physical store; see [save records](docs/formats/save.md).

`oracle --complete-checkpoint-round` keeps the WAIT capture and adds pixels from
the end of the same input round. See [checkpoint phases](docs/cli.md#checkpoint-phases).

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
- [x] M3 graphics and window (implemented; the window still needs hands-on testing)
- [ ] **M4 sound and movies** (live sound works, and the popping we heard is gone in the one game rechecked by ear; YMV animations work; movies play in the preview window; trying them in the games and listening to the other games are next)
- [ ] M5 saves, menus, settings (555 software main-canvas COPY2 supports save thumbnails; fullscreen scenes read the four yscfg scaling modes; full recovery is unfinished)
- [ ] M6 a full playthrough of one game

Archive-only folder lists preserve the packed indices used by scene saves.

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
