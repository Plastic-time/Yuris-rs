# Command line

Every command works on files from your own copy of a game. Run `yuris` without
arguments for a usage summary.

## YPF archives

```sh
cargo run --bin yuris -- ypf list archive.ypf
cargo run --bin yuris -- ypf extract archive.ypf output
cargo run --bin yuris -- ypf extract archive.ypf output --name 'folder\example.bin'
```

`ypf list` prints one line per entry, in archive order, with tab-separated fields:
name, packed size, unpacked size, compressed flag, offset, name checksum and entry
checksum. Sizes and offsets are in bytes, and checksums are in hexadecimal.

`ypf extract` only creates new files. It reports unsafe paths and files that
already exist. If an entry fails, the files extracted before it stay in the output
directory. Use `--name` to extract a single entry by its Shift-JIS name, which is
case-sensitive and must be spelled exactly as in the archive.

The [YPF format notes](formats/ypf.md) list the supported versions.

## YBN scripts

```sh
cargo run --bin yuris -- ybn info ysbin/yst00000.ybn
cargo run --bin yuris -- ybn disasm ysbin --script yst00000.ybn
cargo run --bin yuris -- ybn disasm bn.ypf
```

`ybn disasm` prints the script file name, byte offset, source line, command and
arguments of each instruction, separated by tabs. It takes command names from the
`ysc.ybn` in the input, and labels and variable slots from `ysl.ybn` and `ysv.ybn`
if they are there. YSTB versions 247, 290, 481, 500 and 555 are supported.

The [YBN format notes](formats/ybn.md) describe which fields and tokens are
covered.

## Text mode

```sh
cargo run --release --bin yuris -- run game-data-dir
cargo run --release --bin yuris -- run game-data-dir --choices 1,2,1 --max-lines 20
```

`game-data-dir` is the folder that contains `pac/bn.ypf` or `pac/ysbin.ypf`.
A game is refused if its command table has another size than the tested games of
its YSTB version. Such a game was made with another build of the engine, and the
numbers of its system variables are not known.
Dialogue is printed to stdout. Choices, the coverage summary and the reason for
stopping go to stderr.

To make a choice, type its number, or pass a comma-separated list with `--choices`
to have them made for you. `--max-lines` stops after that many lines of dialogue.
If the game executes 60 million instructions without showing a line or offering a
choice, the run is considered stuck and fails; `--idle-limit N` changes that limit.
`--trace` also prints every executed instruction to stderr.

`--scan` selects the first available option at every choice and suppresses
dialogue output. It reports the last executed instruction and each stub's first
position and dialogue count, alongside the usual totals. The scan stops at END,
an error, a configured limit, or a return to a previously visited title menu after
new dialogue. Returning to the title is reported separately; it does not prove
that a route or game is complete. `--scan` cannot be combined with `--choices`.

See [current VM coverage](formats/vm.md).

## Windows desktop preview

```powershell
cargo run --release --bin yuris -- play 'game-data-dir'
cargo run --release --bin yuris -- play 'game-data-dir' --mute
```

For a 481/555 installation using save mode 1, 2 or 3, select its original engine
executable with `--save-engine original-engine.exe`. The file must be in that game
directory. It is inspected for save-directory identity and is never launched.
Unrecognized images leave the natural save path unsupported. Mode 0 needs no
executable selection.

The Windows `oracle` diagnostic command accepts the same `--save-engine` option.
It requires `YURIS_SAVE_DIR` for its physical replay store. The selected image
supplies the logical path identity; the override supplies the writable location.

`game-data-dir` is the folder that contains `pac/bn.ypf` or `pac/ysbin.ypf`. The
preview runs the game's title screen and story in real time, with mouse and
keyboard input. If a font the game asks for isn't the one you want, use
`--font-substitute requested=installed` to pick another installed font for it.

Sound is mixed in software on its own thread and played on the default Windows
audio device. `--mute` sends silence to the device instead, without affecting
script timing or whether the game sees a working device. It may still open the
device. Offline rendering never does.

Game scripts can save and reload settings through the active save store.
Saving, loading and the settings screens have been used in all nine tested games.
Drapri's BGM setting has been checked across a save and restart. The effect of the
other settings has not been compared with the original.

A menu entry that opens a web page or a folder through FILEACT EXEC opens it in
the default browser or file manager. Many games ask for Internet Explorer with
the page as a parameter; the page opens in the default browser instead, and
Internet Explorer isn't started. Only folders inside the game directory or the
save folder open. Other programs and targets are counted as stubs and never
started. When the shell fails, the command is counted as a stub and the reason
goes to standard error.

FILEACT image exports write BMP, PNG, JPEG or WebP from a plain CPU bitmap.
Desktop play writes below the game folder. Set YURIS_EXPORT_DIR to redirect
those paths to a separate writable folder. Images in the engine's save
namespace use the active save store instead. Rendering and oracle playback
require this variable to export images; otherwise they keep the export stub.
Existing output images are replaced only after a successful write. The WebP
encoder always writes losslessly, including native lossy quality requests
(SET=0..100). See the [file action notes](formats/vm.md#file-actions) for
format selection and bounds.

Sound keeps playing when the window loses focus. From version 290 on, a game can
change that with `SYSTEM BACKGROUNDEXEC=0`; version 247 has no such switch.
Dragging the window by its title bar doesn't interrupt sound either, unless a 555
script has turned on its caption-pause control. Minimizing and resizing the window
don't turn sound on or off.

If the audio device fails, the game carries on and the default device is tried
again, after a second at the latest. Until a device has opened once, `@4` is zero
and `SOUND` is ignored. Losing the device after that changes neither, and voices
keep their place on the software clock.

What you hear is normally 120 ms, and at most 240 ms, behind the `TIME` and `DATA`
values the script reads. Playback stays in step with the device's clock by
adjusting its speed slightly. If the sound thread hits an internal error, the game
ends with a message.

See [desktop graphics coverage](formats/graphics.md#windows-desktop).

## Headless frames

```sh
cargo run --release --bin yuris -- render game-data-dir --at title --out title.png
cargo run --release --bin yuris -- render game-data-dir --at line:1 --out line-1.png
cargo run --release --bin yuris -- render game-data-dir --at frame:20 --out frame-20.png
cargo run --release --bin yuris -- render game-data-dir --at line:30 --out scene.png --sound scene.wav
```

Frames are numbered from 1 and count completed rounds of the virtual scheduler.
The last frame is the round in which the script ends. `--choices 1,2,1` makes the
choices for you, and `--font-substitute requested=installed` replaces one font with
another. The fonts actually used and any stubbed graphics operands are printed to
stderr.

A 555 game splits each layer's rows between drawing workers, and some blend rows
round differently where a split falls. As in the original, the number of workers
follows the processor count, so a frame can differ slightly from one machine to
the next. `render` and the `oracle` diagnostic command take the processor count
from `YURIS_PROCESSORS` when it is set, for example `YURIS_PROCESSORS=4`. `render`
prints the number of workers to stderr, and `oracle` writes it to `result.txt` as
`draw_workers=N`. `play` always uses the machine's own count. See the
[555 worker notes](formats/graphics.md) for the rule.

Line captures wait for the click checkpoint after the requested text record.
When scripts draw the text, capture holds its producing task after `RETURNCODE`
queues that record. The text consumer continues to its click wait. The capture
then finishes the other scene tasks due at that timestamp.

`--sound` also writes everything mixed from the start up to the captured moment of
virtual time, as a 44.1 kHz 16-bit stereo WAV file. It doesn't open a sound device.
The PNG and the WAV need different paths, and if rendering fails, an existing WAV
is left untouched. Without `--sound`, nothing is decoded for mixing.

The WAV can sound different from `play` in a few ways. Samples beyond the 16-bit
range are clipped, and a sound that gets cut off ends abruptly, whereas `play`
limits the former and fades out the latter. When a script polls the clock in a
loop, virtual audio time moves on but the WAV doesn't, so the sound skips ahead
and may click. The [sound notes](formats/sound.md) give the original control
formulas and the resampling used for offline rendering.

See [graphics coverage](formats/graphics.md).

YMV animations work in `run`, `render` and `play`. The script picks every frame
itself; the FPS stored in the file does not start a timer. See
[YMV behavior and limits](formats/ymv.md). Desktop MPEG/ASF `MOVIE` playback
presents pictures and mixes PCM through the existing audio device. `run` and
`render` use measured duration instead.
See [movie decoding and commands](formats/movie.md)
for supported formats, worker interfaces and native compatibility limits.

## Checkpoint phases

`oracle --complete-checkpoint-round` retains the selected WAIT's state and
original image, then finishes the remaining task passes in that input round.
It writes `completed-rgba.bin`, `completed-frame.png` and `pixel-phase.tsv` in
the same point folder before publishing `POINT` or reading the next input.
The phase file records the WAIT visit, input frame and clock, the completed
pixel frame and clock, and `drained_wait_visit`.

The controller's next `continue N` must exceed `drained_wait_visit`. Later WAITs
in the completed round have already run. If execution ends before the round
completion callback, the command reports an incomplete checkpoint. Without
this option, the controller still pauses at the selected WAIT.

## Real-game tests

Set `YURIS_EREWHON` to a local Erewhon data directory and `YURIS_SAMPLES` to the
folder that holds the other eight games. Then run
`cargo test --release --test real_games -- --nocapture` to run the optional
real-game tests, or to see which ones are skipped. The tests set
`YURIS_PROCESSORS=4`, so their expected frames don't depend on the machine.
