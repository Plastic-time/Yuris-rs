# Movie decoding and commands

Native addresses use the [build defaults](README.md#executables-behind-the-addresses).
The 500 references on this page use euphoria disc, as pinned in the native
command table below. System-library probes are identified separately from
inspections or runs of the engine.

`yuris-host::movie` decodes MPEG-1 program streams, MPEG-1 I/P/B/D pictures
and MPEG-1 Layer II audio. ASF uses Windows Media Foundation for WMV3, WVC1,
WMA v2 and WMA Pro. Decoding opens no window or audio output device.
MPEG-2 program streams/video, free-format MP2 and MPEG-2/2.5 Layer II return
`Unsupported`. ASF returns `Unsupported` on other platforms or when the
required system component is unavailable.

Desktop `play` presents movie pictures and mixes PCM through the existing audio
device. `run` and `render` keep duration emulation. The ordinary renderer and sound mixer retain their sources.

## Reader contract

**Observed (481 MOVIEINFO).** Erewhon `0x44cea0` reads a four-byte word
and five further bytes from a newly opened file. Maggot Baits `0x44ca04`
reads the same word and only one further byte. Both close that stream before
classifying CODEC from the first five bytes (`0x44d044/0x44cb54`).
**Derived.** With five readable header bytes, the four extra reads do not
change that classification. Their different positions belong to a private
stream that has already been closed, not a retained playback cursor.
**Open.** Headers shorter than five bytes, native CRT partial-read/error
behavior and unrelated selectors have not been proved equivalent.

```rust,no_run
use std::fs::File;
use yuris_host::movie::MovieDecoder;

// Construct, use and drop on the decoding worker, including COM ownership.
let mut movie = MovieDecoder::open(
    File::open("movie.dat")?,
    File::open("movie.dat")?,
)?;
let initial = movie.metadata();
// initial.duration is None: playback does not need a whole-file duration scan.
while let Some(frame) = movie.next_video()? {
    // Owned Y, Cb, Cr planes, their strides, frame format and exact PTS.
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

Both inputs implement `Read + Seek + Send + 'static`. They address identical,
immutable bytes with **independent seek positions**. Open a file twice;
`File::try_clone` can share the underlying position. MPEG elementary traversals
discard other tracks instead of accumulating their packets. The Windows reader
is confined to its opening thread. Move the inputs to that worker before opening.

`open` reads initial formats and presentation times. After finding a usable
track, probing is limited to 1 MiB plus bounded packet/read lookahead. It also
stops when the system headers seen so far announce no other track. A later header
can still list one, as on Video CDs, and that track stays pending. Very late or
unknown tracks are pending too instead of delaying playback. `pending_streams()` distinguishes
unknown video/audio from confirmed absence. Requesting that track with
`next_video`/`next_audio` discovers its first usable unit and updates metadata,
or reports absence at EOF. The earliest start can also update on discovery.
`open_with_duration`
also measures the end in one file traversal. One demuxer discovers stream IDs
and feeds two syntax parsers, each with at most one queued PES. MP2 duration
scanning validates the same frame payload and CRC but omits synthesis. ASF
duration measurement uses one Source Reader for native video timestamps and
decoded audio sample counts. Compressed ASF audio durations can be quantized
to milliseconds and cannot determine an exact PCM end. A scan that reaches
damage measures up to it. One that fails earlier leaves the duration unknown;
the movie still opens.

`scan_duration` supplies the separate duration operation. It resets both
decoding cursors to the beginning, even after an unsuccessful scan. Call it
before playback, or use a separate reader on a metadata worker while playing.
`rewind` clears references, synthesis history and clock ownership. It does not
erase accumulated diagnostics. ASF scanning uses a temporary native reader
with its own logical input cursor. A failed system reader is released and
rebuilt on rewind; no further methods are called after its stream-error flag.

Metadata contains initial video/audio formats, the earliest presentation time
seen during the probe and an optional duration. A full scan uses the last PTS
plus unit duration, taking the longer track and subtracting the earliest start.
Each video frame carries its own format, including changes during the stream.
Frames preserve pixel aspect ratio, frame rate, matrix, range and fractional
display aperture; plane data remains uncropped. ASF files need not store a frame
rate, so `frame_rate` is optional. Unknown (zero) pixel aspects, matrices and
ranges use the same defaults as missing ones. MPEG uses BT.601 limited range.
`bt601_limited_rgb` is the single integer YUV-to-RGB conversion boundary.

`MediaTime` is signed integer ticks over a nonzero 64-bit rate. Rational
arithmetic preserves sample periods without repeatedly rounding to milliseconds.
PTS, DTS and SCR retain their file epoch, including 33-bit wrap. Subtract
metadata `start` to obtain elapsed time. A PES timestamp belongs to the first
access unit beginning in that packet; a split prefix belongs to the packet
containing its first byte. Further units infer time from frame/sample counts.
Units before the first timestamp of a stream infer it backwards. Opening searches
64 units for that timestamp. A stream without any starts with the other one.
`TimestampOrigin` distinguishes those cases. B pictures are returned in display
order. Ten-bit temporal references also unwrap across long GOPs.

## Damage and storage

`DecodeError::class` distinguishes recoverable progress from a terminal error.
A recoverable call consumed input and the next call resumes later. A terminal
error is reported once; subsequent calls return `None` until rewind. Available
bytes from a truncated PES and buffered reference pictures are delivered first.
Actual source I/O errors remain terminal, including I/O errors whose kind is
`InvalidData` or `UnexpectedEof`.

Bad PS headers and stray start codes resynchronize to a later packet. A payload
is read only after its header is valid. MPEG-2 marks make a file `Unsupported`
only before its first MPEG-1 pack or picture; later ones are damage. A bad
video header is skipped. Bad slices conceal missing macroblocks from a reference
or neutral samples, set `damaged`, and retain that picture in the reference and
display queues. Slices that decode more than four times the picture are dropped.

A B picture whose later reference is missing is returned after the reference
that remains, so display order holds. B pictures stay marked as damaged until
the next reference. A temporal reference more than 64 pictures from the last
reference is taken for damage. One that jumps back to the start of a group is
taken for a lost group header. A damaged one can still move pictures without a
PTS by up to 64 frames, until the next PTS.

Any bytes between two Layer II frames report recovery and preserve an inferred
time gap; a later explicit PTS takes precedence. When the lost frame size is
unknown, the gap uses the preceding frame size and rate. A header that differs
from the previous one counts only when another header follows its frame. An
ID3v2 tag of at most 4092 bytes is skipped without a gap when a frame or the end
follows it. Reserved MP2 scale
factor 63 conceals its subband. Out-of-range grouped codes retain the complete
third radix digit and mark damage.

A timestamp more than ten seconds from its pack clock, or a PTS that far from its
DTS, is ignored and its unit infers the time. A second one in the same stream
that agrees with the first is accepted: that stream has its own clock. A pack
clock that moves by about half of its 26.5 hour range is ignored. Timestamps are
then compared with the last one that was used.

A program end code ends the stream unless a pack follows it. A pack clock that
goes on by at most ten seconds continues the movie. Any other clock starts
another file, which continues from the last pack clock before the end code that
its neighbor or a timestamp agrees with. Until something agrees with the first
clock of such a file, the next pack can replace it. Files of one pack each
overlap. Anything else after an end code is ignored.

The first video and the first audio stream are decoded. If only one packet of
such a stream appears and eight of another one follow within the first 1 MiB,
the id of the first packet was damaged and the other stream is decoded.

Opening can retain a usable track when the other has no usable access units, an
unsupported ASF codec or damage in its first unit.
`diagnostics()` returns the unavailable-track reasons, the number of different
issues up to 4096 and the first 64 of them. Each issue has a class and position: container offsets are
file bytes; video/audio offsets are elementary-stream bytes. Clock ranges are
bounded at 4096. Overflow evicts the oldest mapping, records its position and
allows affected units to infer timestamps. Probing, decoding, measuring and
rewinding read the same bytes; an issue counts once. The system reader reports
only terminal ASF errors, without a position. An input that fails while an ASF
file is opened or measured is an error, like for MPEG.

Internal work buffers have a 64 MiB budget checked before allocating from
dimensions. MPEG start-code units are limited to 8 MiB, PES payloads to 65,535
bytes and MP2 framing lookahead to 4096 bytes. Audio synthesis history is fixed.
The budget excludes caller-retained output frames, input-provider storage and
Media Foundation's private allocations. Consumers must bound their output
queues separately.

## Native command evidence

**Observed** means the named executable's instructions and command table were
read. **Host policy** describes this implementation's choices.
**Open** identifies a boundary the inspected instruction chain does not settle.
Addresses below identify these executable SHA-256 values, independently of
filenames or installation paths:

| Build | Executable SHA-256 | MOVIE / MOVIEEND / MOVIEINFO |
| --- | --- | --- |
| 247 | `07f87c19c1de1ee72ee640f56b9c74c3597bf351dd696357bcddaa1548229a0f` | `0x425514` / `0x425bf8` / `0x425c3c` |
| 290 | `f2fadf35c058158c09d11ffba97b554269e9f306716bcfb0426663d3cc873b73` | `0x432a00` / `0x4330ac` / `0x4330f8` |
| 481 | `a2e27ed71683b760ef203b4683ec6e2e99d3d99cf5700694913ed57ebbc63aaf` | `0x44c580` / `0x44ce4c` / `0x44cea0` |
| 500 | `d5c7579a122a9f0e22dd8cc8897ef892972026516dc78fb3c8f0f4838b1d3ed8` | `0x43afec` / `0x43b834` / `0x43b888` |
| 555 | `a5661c0ba64c49172c3a5b576c259b32fe4fa9a046cbf6eb390a0f232c63d3d7` | `0x449c58` / `0x44a238` / `0x44a28c` |

| Rule and status | 247 | 290 | 481 | 500 | 555 |
| --- | --- | --- | --- | --- | --- |
| Observed: MOVIE operands | FILE, PLAY, X, Y, SX, SY, VOLUME, METHOD | Same | No METHOD | No METHOD | No METHOD |
| Observed: INFO operands | PLAY, X, Y, SX, SY, VOLUME, LET | Same | Adds CODEC before LET | Same as 247 | Same as 481 |
| Observed: execution order | X, Y, SX, SY, METHOD, FILE, VOLUME, PLAY | Same, METHOD ignored | No METHOD step | No METHOD step | No METHOD step |
| Observed: method | Supplied low byte selects DS or MCI | Settings choose; operand ignored | Settings choose | Settings choose | Settings choose |
| Observed: missing FILE | Fatal diagnostic `0x1967c` | Same | Same | Same | Silent return; skip VOLUME and PLAY |
| Observed: MCI preparation | FILE closes/opens MCIWnd; DS filename unchanged | PLAY opens | PLAY opens MPEGVideo | Same | Same |
| Observed: MCI open failure in PLAY | Window without media accepts PLAY; set PLAY=1 | Set PLAY=1 | Set PLAY=1 | Set PLAY=1 | Set PLAY=1 |
| Observed: END | Release selected backend; clear filename only for DS | Always clear filename | Same | Same | Same |
| Observed: settings (`yscfg.dat`) | Ignore file; default method 1 | First DWORD 0/1 selects method | Same | Same | Same |
| Host policy: emulation | Game-clock duration completion, common decoder | Same | Same | Same | Same |
| Window, input and focus | [Measured](#playback-window) | Same | Same | Same | Same |
| Open: system sleep during playback | Runtime observation needed | Same | Same | Same | Same |

All operands are evaluated and guarded before any state or host call changes.
PLAY, METHOD and numeric INFO selectors accept a low unsigned DWORD of 0 or 1;
PLAY starts/stops only when the **complete** integer equals 1/0. VOLUME accepts
low unsigned DWORD 0 through 256. SX/SY require the supplied signed i64 to be
at least 1, with no upper bound. X/Y have no numeric guard. Floats truncate
toward zero; invalid conversion produces `i64::MIN` before these checks.

Coordinates use signed DWORD state, i64 assignment/add/subtract/multiply/divide,
then retain the low DWORD. Division truncates; division by zero and unknown
assignment tags preserve the old value. Only the supplied operand is guarded,
so a valid assignment can produce a zero or negative size. FILE applies defaults
to *absent* coordinates after supplied assignments: X/Y=0, SX/SY=configured
game dimensions. These changes precede file preflight and survive its failure.

FILE preflight resolves a readable loose file through the shared resource path
service. ASCII case/slash handling preserves CP932 trail bytes. The VM retains
the resolved file instead of normalizing it again. A genuine archive member
does not fall through to movie decoding. Container sniffing determines format,
including loose files with an archive-like extension. Successful FILE clears
the script PLAY byte but does not release an old DS resource. PLAY=1 then
releases/reopens it; an empty DS filename fails before release. A failed reopen
can leave the old PLAY byte equal to 1. PLAY=0 stops the selected backend and
retains its resource. END releases only that backend, clears PLAY and restores
volume 256; coordinates persist.
The settings file name is prefixed with the directory of the executable (290
`0x571440`, built at `0x4071d8`; 555 `0x660c20`, built at `0x410e1d` from
`GetModuleFileNameA`). Here it is read from the game root.

247 MCI keeps one MCIWnd window: PLAY=1 sends `0x806` without reopening or
seeking, and PLAY=0 sends `0x808` (`0x4258bc`, `0x430938`). What the window
does was measured with a separate program on Windows 11, not in the game.
STOP keeps the position and the next PLAY resumes there. PLAY after the end
starts over. The natural end posts one stop notification and leaves the window
visible. A window is returned even for a missing or unreadable file; the
system shows an error dialog and `0x806` still returns 0. No stop notification
follows opening. Duration emulation does the same without the dialog. A script
that waits for PLAY to clear then waits forever. Other versions reopen on PLAY.

DS empty-name/open diagnostics are `0x18c86`/`0x18c90`, state 0. The handler
yields this task for one round; it does not stop the whole game. Those sites
are near 247 `0x4259a5`, 290 `0x432d37` and 555 `0x44a1f1`. The inspected MOVIE
chains do not consume the ERROR command's MOVIE switches. 247 also has an MCI
preparation diagnostic, `0x18c9a`, for a window that could not be created; no
file was found to cause it, and this implementation does not emit it.

A FILE that does not open takes another branch: 247 `0x4256e6`, 290 `0x432d59`,
481 `0x44c75e`, 500 `0x43b1ca` and 555 `0x449e34`. The first four report the
fatal `0x1967c`; 555 returns silently. Any open error counts, including a file
locked by another program. Trailing spaces and dots in a name are kept, so a
name that plain Win32 paths would trim is missing here; sounds share this rule.

Raw volume is stored and queried. DS receives 0 -> -10000; otherwise
`clamp(trunc(4000 * log10(v / 256)), -10000, 0)` hundredths of a dB.
MCI receives `trunc(v * 1000 / 256)`. INFO chooses the first supplied selector
in PLAY, X, Y, SX, SY, VOLUME, CODEC order, even when the selector value is 0.
Without a selector it leaves storage untouched. LET uses the shared numeric
setter, including its default destination and bounds/type behavior.

CODEC decides from the first five bytes; 481 reads nine (`0x44cfcf`), 555 five
(`0x44a3bb`). Missing file -> 0; MPEG-1 pack -> 1; MPEG-2 pack -> 2; other
opened content -> 255. Short reads are zero-filled by this implementation. The original used an uninitialized short-read tail.
Native CODEC prepends a directory (481 `0x683680`, 555 `0x660d40`). 481 copies the
executable's directory into it (`0x463cf1`). Only under the development system,
where the engine starts the compiler, it is the project directory that the
compiler returns (`0x461574`, `0x4618b2`). It does not follow the SOUND directory.
The CLI uses its mounted game-root path service.

Native DS Complete/UserAbort release the graph and clear PLAY; ErrorAbort
leaves the byte/resource intact. Completion events carry backend and generation
to reject stale EOF from an earlier playback. `MovieReply::Opened` explicitly
selects duration emulation. Live desktop playback returns `Started` and completes
through `Host::movie_completed`; game-clock jumps cannot manufacture a media EOF.
The emulated end counts from the moment
opening finishes, as the native media clock does. The `es.MoviePlay` wait
shortcut respects running playback instead of immediately synthesizing a skip
click. Later scripts name that loop differently and have no shortcut.

A script that polls PLAY without a WAIT would never see a headless clock move.
After 65,536 instructions at one time, `run` and `render` add 16 ms for every
further 1024. These steps are not frames. `render` on 290 keeps its older rule of one
millisecond per 1024 instructions instead. The instruction limit ends such a
loop after about 15 minutes of movie time. Every movie loop in the samples waits.

555 also declares MOVIE2/END/INFO (`0x44a6d8`, `0x44ad64`, `0x44ad88`).
A census of twelve script archives found zero uses of all three. They retain
their existing stubs. Their DLL-backed object and cross-reads of MOVIE state
are not implemented; table presence alone does not prove operand consumption.

## Reference measurements

The native executables give a file to DirectShow. The same 32-bit chain was
measured on Windows 11 without a window or a sound device: `RenderFile`, then
sample grabbers in place of the two renderers. MPEG-1 uses the MPEG-I Stream
Splitter, MPEG Video Codec and MPEG Audio Codec, ASF the WM ASF Reader and the
Windows Media decoders. The executables were not run or changed for this.

40 sample movies, 36 of them MPEG-1: the number of pictures, every picture time,
the number of audio samples and the end of playback agree, except as listed.
"Intentional" marks where this implementation differs on purpose.

- A video stream without `sequence_end_code` loses its last coded picture, or two
  when B pictures end it. Intentional: every decoded picture is returned.
- Two movies lose their first audio frame, 26 ms. Intentional: it is returned.
- `GetDuration` leaves out the last picture of one movie and adds 466 ms of
  preroll to ASF files. The executables do not call it. They wait for
  `EC_COMPLETE`, which the duration here matches.
- One movie is MPEG-2 and plays through the system MPEG-2 decoder. It is
  unsupported here.

84 copies of two movies with one kind of damage each:

- A PTS that is wrong by a few seconds is used as it is, by both. One after the
  end of the file loses its picture. The last one sets that end, and its picture
  can wait for hours. Intentional: a time that far away is inferred. A wrong bit
  in a pack clock has no effect in either.
- Times that jump and stay there are kept by both. Here one unit passes first.
- Pictures and audio before the first PTS are dropped. Without any PTS in one
  stream almost nothing plays. Intentional: times are inferred.
- An end code before another pack is skipped by both. Joined files play in
  sequence; the second part starts 3 ms later there. An end code in place of the
  system header makes the file unreadable there. Intentional: it plays here.
- A damaged id of the first video packet leaves no picture there.
- ASF files with a missing or a longer zeroed region play up to it and end with
  `EC_ERRORABORT`. The executables ignore that event, so PLAY stays 1. Here a
  missing region ends playback too, and earlier: the system reader reads ahead
  and drops what it has. With 3000 bytes missing at four places of one 19 second
  file, the video was unusable twice, ended 8 seconds early once and was complete
  up to the damage once. Audio and video can end at different times, and the
  measured duration differs by up to a second between runs.
  Intentional: a zeroed region is skipped and playback goes on.

VMR-7 reports `GetAspectRatioMode` 0: a picture fills the movie rectangle and its
pixel aspect ratio has no effect, as for the 200:219 sample. On an interactive
desktop the graph connects YUY2 for MPEG-1, marked as limited-range BT.601, and
unmarked NV12 for WMV; the display hardware converts them. Without a suitable
surface the decoders convert to RGB32 themselves. The MPEG-1 decoder does this,
with `u` and `v` around zero, arithmetic shifts and 1 for a true condition:

```text
t = (y-16)*298 >> 8;  rv = 409*v >> 8;  gu = -100*u >> 8;  gv = -209*v >> 8;  bu = 516*u >> 8
r = t + rv
g = t + gu + gv + (t<0) + (rv<0) - (r<0)
b = t + bu + (t<0) + (gu<0) + (gv<0) - (g<0)
```

14,592 colors agree exactly, except that a blue of 512 or more wraps to zero. WMV
has the same form with 208 in place of 209, within two levels and also at 1080p.
Intentional: `bt601_limited_rgb` rounds and saturates.
The luma of the native MPEG-1 decoder differs by 0.5 to 1.3 on average and by up
to 20 in single samples, the error of its faster IDCT.
**Open:** the matrix a display driver selects for unmarked HD pictures.

### Playback window

Measured with separate programs on Windows 11 that make the same calls as the
executables, with a movie on a hidden desktop and without a sound device. The
executables were not run.

- The renderer makes a window of class `VideoRenderer` on a thread of its own and
  puts it into the main window, above everything that the game draws.
- Mouse buttons, movement and keys that arrive at that window are not passed on:
  no message drain is set. The wheel is passed on. The keyboard focus stays with
  the main window, so keys arrive there.
- The thread of that window shares its keyboard state with the main window. The
  executables read the mouse buttons with `GetKeyboardState` each round (247
  `0x402585`, 290 `0x403dd8`, 481 `0x4040d4`, 500 `0x403e43`, 555 `0x404138`), so a
  held button on the movie is seen. A press and release within one round would be
  seen only in the window messages, which do not arrive. Intentional: they do here.
- Activation messages and minimizing do not pause playback.
- PLAY=0 only stops the graph. The last picture stays visible above the game, also
  after repainting, until END, until PLAY=1 opens the movie again or until the
  program ends. The natural end and `EC_USERABORT` run the cleanup and hide it.
- In 247 the MCIWnd window behaves the same. It also keeps the last picture after
  the natural end, because the stop notification does not close it.

## Standards and checks

VLC assignments and MPEG-1 differences use [ITU-T H.262](https://www.itu.int/rec/T-REC-H.262).
Layer II allocation/quantization tables use the public
[CD 11172-3 draft](https://courses.e-ce.uth.gr/CE401/tree_menu/tutorials/MPEG1/MPEG1_3.PDF),
Tables 3-B.2a-d and 3-B.4. The 512 synthesis-window integers also agree with
the analysis window in [ETSI EN 300 401](https://www.etsi.org/deliver/etsi_en/300400_300499/300401/01.04.01_60/en_300401v010401p.pdf).
Table tests check prefix/domain coverage, allocation totals and reconstruction
gain. IDCT tests use IEEE-1180 error bounds against an independent direct
transform. Optional FFmpeg tests compare decoded planes, PCM and timestamps
through the public movie boundary. FFmpeg is an external test reference, not a
runtime dependency.
If FFprobe omits a MPEG tail timestamp, a second reference pass generates
missing PTS and checks that every existing timestamp stays unchanged.

Media Foundation ABI follows the Microsoft SDK's `mfobjects.h`,
`mfreadwrite.h` and `objidl.h`. Output tests cover signed/padded NV12 stride,
fractional aperture, changing geometry/color attributes, allocation bounds,
IStream short reads/seek/refcounts, and failed source creation cleanup. Actual
mid-stream ASF format changes and a system without installed codecs require
additional platform fixtures; media-type tests alone do not establish those
runtime cases.
ASF decoding uses the installed Microsoft system codecs. Their pixels can
differ from FFmpeg; DirectShow with the Microsoft decoders is the reference.
Use `YURIS_MOVIE_MEASURE_ONLY` only to collect ASF comparison statistics;
a successful measurement does not establish a match with DirectShow.
The system WMV decoder has worker threads of its own, as many as the machine has
processors unless `MFPKEY_NUMTHREADSDEC` says otherwise. Measured on Windows 11
with several decoders in one process: about a third of the runs changed some
pictures at the default and at 8 to 24 threads, one of 250 at 3, none of 250 at
1, 2 and 4, and none of 200 more at 1. The reader sets one. A 1080p picture then
takes 2 to 2.5 ms on average and 7.5 ms at most.
Each time `MFCreateSourceReaderFromByteStream` refuses a file, two more process
handles stay open. The system's own memory stream shows the same.

## Desktop playback

`play` uses `MovieReply::Started`. `run` and `render` keep duration emulation
through `MovieReply::Opened`. Without a device, and half a second after one last
played a frame, the movie follows the system clock without sound. A device that
appears or goes on continues from there; until it plays the first frame the
movie waits, once.

Each backend owns a decoding worker. That worker opens two independent input
handles, owns all decoder and COM state, normalizes PCM and converts pictures.
It fills the sound queue, half a second, before it decodes a picture and again
before it converts it. The window
only retains a shared BGRA surface. A message timer keeps presentation
working inside native move/resize loops. The parent clips its child windows from
ordinary canvas repainting. See "Playback window" for the measured native rules.

Opening preserves the synchronous command reply. During the wait the host only
handles paints, timers and posted messages. Keys and buttons stay in the system
queue, as they do while the native engine opens a file. Game time goes on. The
host does not run script tasks or deliver completions. For 555, direct `WM_CLOSE`
cancels the wait unless it only destroys a mode-3 secondary window. A mode-2
`SC_CLOSE` also cancels it, even when Windows keeps the HWND. Mode-0 script close
requests and mode-1 confirmations are handled after the wait. Older versions
retain their mode-2 cancellation path. Cancellation does not join a decoder.

Voiced movies use the shared device's consumed frame count at 44,100 Hz. Their
anchors include the common limiter's delay. Silent movies use monotonic time.
A discontinuity above one second holds the previous position. This sleep policy
remains **Open** against the native engine. Both 247 backends have independent
queues and clock anchors. Decoder references are always decoded; expired display
pictures can be discarded. A machine that is always late still shows four a
second.

PCM is clipped before resampling and again before output. `MoviePcm` uses the
ordinary mixer's sinc kernel, retaining filter history across adjacent packets.
Timestamps within 20 ms of the sample count continue it: ASF times are whole
milliseconds. Larger displacements take the timestamp.
Mono is duplicated; inputs with more than two channels use the first two. Movie
and ordinary sound share one device and one final limiter. Native volume units
select each backend's gain. Gain slew is limited to a full-scale change per four milliseconds;
at the start, the end, a gap, stop or replacement the difference to the last value
decays over eight milliseconds. One unusable track does not prevent the other from playing.

Picture conversion uses the single `bt601_limited_rgb` boundary. Chroma uses
nearest 4:2:0 samples. Scaling applies bilinear RGB interpolation with rounded
eight-bit weights; its difference from an independent floating-point calculation
is at most one code value. A 1:1 picture bypasses scaling. Pixel aspect ratio does
not change the destination rectangle. See "Reference measurements".

`PlaybackStorage` checks a static per-movie estimate before allocating a source
size. Its 64 MiB allowance includes seven padded YUV pictures, bounded inputs, PCM
and resampling storage. It excludes system codec allocations. The five BGRA
surfaces have their own bound of 3840x2160 each; a larger window stretches them.
Separate backends and retiring workers have separate estimates. After a resize
has had no successor for 50 ms the worker makes the two queued pictures and the
one in the window again. Until then the window scales what it has without smoothing. At most two worker lifetimes
per backend can remain active or retiring. A third open pumps messages until one
retires. Cancellation permits an already-running conversion to finish but does
not start another surface allocation.

Stop freezes the movie clock and clears producer queues. The display keeps its
last picture, in any window size. A 247 MCI resume rewinds and decodes to the saved consumed position
on the same worker and retained input handles. After natural end its next play
starts from the beginning. Completion is delivered once with backend and
generation. A failed track is independent of the other track; when no usable
track remains, the core retains its native error-abort behavior.

`Host::movie_window_state` only synchronizes native fullscreen and resize gates.
It does not govern playback. Initial state, FILE, METHOD, PLAY, END, failures and
natural completion publish the resulting state. Save/load is outside this stage.
