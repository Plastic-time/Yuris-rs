# Command line

Every command reads files from a copy of the game you own. Run `yuris` without
arguments for the usage.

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
See the [YPF format notes](formats/ypf.md) for version coverage.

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
See the [YBN format notes](formats/ybn.md) for field and token coverage.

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
[Current VM coverage](formats/vm.md)

## Windows desktop preview

```powershell
cargo run --release --bin yuris -- play 'game-data-dir'
cargo run --release --bin yuris -- play 'game-data-dir' --mute
```

Open the directory containing `pac/bn.ypf` or `pac/ysbin.ypf`.
The preview runs the game's title and dialogue scripts with a real clock,
mouse and keyboard. `--font-substitute requested=installed` overrides the
installed font selected for a requested face.
Sound runs on its own thread through the software mixer and the Windows
default audio device. `--mute` sends zero PCM to that device while retaining
the same script timing and device-availability result. It can still open a
device; offline rendering never does.

Settings that a game stored in its `save` directory are not read yet. Volumes
are those the scripts start with, usually the highest.

Focus loss continues sound by default. `SYSTEM BACKGROUNDEXEC=0` pauses it
from version 290 onward; 247 has no such switch. Caption movement continues
sound unless a 555 script enabled its caption-pause control. Minimize and
resize have no separate sound toggle. Device errors leave the window running
and the default device is tried again, at the latest after a second. `@4` is
zero, and SOUND ignored, until a device opened once; losing it later changes
neither, and voices keep their software time. Output is 120 ms behind script
TIME and DATA, at most 240 ms, and follows the device's clock by a small rate
correction. An internal error of the sound thread ends the game with a message.
[Desktop graphics coverage](formats/graphics.md#windows-desktop)

## Headless frames

```sh
cargo run --release --bin yuris -- render game-data-dir --at title --out title.png
cargo run --release --bin yuris -- render game-data-dir --at line:1 --out line-1.png
cargo run --release --bin yuris -- render game-data-dir --at frame:20 --out frame-20.png
cargo run --release --bin yuris -- render game-data-dir --at line:30 --out scene.png --sound scene.wav
```

Frame numbers start at 1 and count completed virtual scheduling rounds.
The round in which the script ends is the last one.
Use `--choices 1,2,1` to replay choices and `--font-substitute requested=installed` to choose a different installed face explicitly. The renderer prints the resolved faces and any stubbed graphics operands to stderr.

`--sound` writes the software mix from the start through the captured virtual
time as 44100 Hz stereo16 WAV. It opens no sound device. What exceeds 16 bits
is clipped in the file, and a sound that is cut off breaks off; `play` limits
the one and fades the other, see the sound notes. The WAV and PNG need separate
paths, and a render that fails leaves an existing WAV as it was.
Without this option, rendering does not decode PCM for mixing. Where a script
polls the clock in a loop, virtual audio time moves on while the WAV does not,
so the sound skips ahead and can click there. The native control formulas
and explicit offline resampling policies are in the [sound notes](formats/sound.md).
[Graphics coverage](formats/graphics.md)

Script-driven YMV animations work in `run`, `render` and `play`. FILE loads a
source and FRAME chooses a frame; the FPS metadata does not start a timer.
See [YMV behavior and limits](formats/ymv.md). MPEG/ASF MOVIE playback remains
unimplemented.

Set `YURIS_EREWHON` to a local Erewhon data directory. Set `YURIS_SAMPLES`
to the local root of the eight sample installations. Run
`cargo test --release --test real_games -- --nocapture` to see the optional
game regressions or their skip messages.
