# Movie decoding and commands

`yuris-host::movie` decodes MPEG-1 program streams, MPEG-1 I/P/B/D pictures
and MPEG-1 Layer II audio. ASF uses Windows Media Foundation for WMV3, WVC1,
WMA v2 and WMA Pro. Decoding opens no window or audio output device.
MPEG-2 program streams/video, free-format MP2 and MPEG-2/2.5 Layer II return
`Unsupported`. ASF returns `Unsupported` on other platforms or when the
required system component is unavailable.

The current CLI implements command state and duration-based completion in
`run`, `render` and `play`. Movie pixels and PCM are not presented yet. The
ordinary renderer and sound mixer continue to process their existing sources.

## Reader contract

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
to milliseconds and cannot determine an exact PCM end. A scan that fails leaves
the duration unknown; the movie still opens.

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

Opening can retain a usable track when the other has no usable access units.
`diagnostics()` returns the unavailable-track reasons, total issue count and
the first 64 issues. Each issue has a class and position: container offsets are
file bytes; video/audio offsets are elementary-stream bytes. Clock ranges are
bounded at 4096. Overflow evicts the oldest mapping, records its position and
allows affected units to infer timestamps. Issues found while opening and again
while decoding are counted each time. ASF issues are not recorded; the system
reader does not report them.

A PTS is not checked against the pack clock. One wrong bit in it can move the
start or the end of a movie by hours. A program end code ends the stream even
when packs follow it. **Open:** what the native decoders do in both cases, and
for an ASF file with one damaged region, which the system reader can refuse.

Internal work buffers have a 64 MiB budget checked before allocating from
dimensions. MPEG start-code units are limited to 8 MiB, PES payloads to 65,535
bytes and MP2 framing lookahead to 4096 bytes. Audio synthesis history is fixed.
The budget excludes caller-retained output frames, input-provider storage and
Media Foundation's private allocations. Consumers must bound their output
queues separately.

## Native command evidence

**Confirmed** means the named executable's instructions and command table were
read. **Inferred** describes the host policy derived from those observations.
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
| Confirmed: MOVIE operands | FILE, PLAY, X, Y, SX, SY, VOLUME, METHOD | Same | No METHOD | No METHOD | No METHOD |
| Confirmed: INFO operands | PLAY, X, Y, SX, SY, VOLUME, LET | Same | Adds CODEC before LET | Same as 247 | Same as 481 |
| Confirmed: execution order | X, Y, SX, SY, METHOD, FILE, VOLUME, PLAY | Same, METHOD ignored | No METHOD step | No METHOD step | No METHOD step |
| Confirmed: method | Supplied low byte selects DS or MCI | Settings choose; operand ignored | Settings choose | Settings choose | Settings choose |
| Confirmed: missing FILE | Fatal diagnostic `0x1967c` | Same | Same | Same | Silent return; skip VOLUME and PLAY |
| Confirmed: MCI preparation | FILE closes/opens MCIWnd; DS filename unchanged | PLAY opens | PLAY opens MPEGVideo | Same | Same |
| Confirmed: MCI open failure in PLAY | Window without media accepts PLAY; set PLAY=1 | Set PLAY=1 | Set PLAY=1 | Set PLAY=1 | Set PLAY=1 |
| Confirmed: END | Release selected backend; clear filename only for DS | Always clear filename | Same | Same | Same |
| Confirmed: settings (`yscfg.dat`) | Ignore file; default method 1 | First DWORD 0/1 selects method | Same | Same | Same |
| Inferred: host emulation | Game-clock duration completion, common decoder | Same | Same | Same | Same |
| Open: OS display, input forwarding and focus/sleep effects | Runtime observation needed | Same | Same | Same | Same |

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
The settings file name is prefixed with a buffer whose content was not traced
(290 `0x571440`, 555 `0x660c20`). Reading it from the game root is inferred.

247 MCI keeps one MCIWnd window: PLAY=1 sends `0x806` without reopening or
seeking, and PLAY=0 sends `0x808` (`0x4258bc`, `0x430938`). What the window
does was measured with a separate program on Windows 11, not in the game.
STOP keeps the position and the next PLAY resumes there. PLAY after the end
starts over. A window is returned even for a missing or unreadable file; the
system shows an error dialog and `0x806` still returns 0. No stop notification
follows opening. Duration emulation does the same without the dialog. A script
that waits for PLAY to clear then waits forever. Other versions reopen on PLAY.
Whether a natural end always posts the stop notification is **Open**.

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
**Open:** native CODEC prepends a separate buffer (481 `0x683680`,
555 `0x660d40`); its upstream initialization and IAT contracts remain unknown.
The CLI uses its mounted game-root path service. This policy does not establish
that the native prefix was empty or followed the SOUND directory.

Native DS Complete/UserAbort release the graph and clear PLAY; ErrorAbort
leaves the byte/resource intact. Completion events carry backend and generation
to reject stale EOF from an earlier playback. `MovieReply::Opened` explicitly
selects duration emulation, used in all current CLI modes. Future playback can
return `Started` and complete through `Host::movie_completed`; game-clock jumps
then cannot manufacture a media EOF. The emulated end counts from the moment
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
Several system decoders running in one process sometimes change a few pictures
of one of them. Measured on Windows 11: 48 of 2778 pictures in one run; in
another 3 pictures, by at most 18 levels and 0.0025 on average. One decoder at a
time gave identical output in every run. The cause is not established.
Each time `MFCreateSourceReaderFromByteStream` refuses a file, two more process
handles stay open. The system's own memory stream shows the same.
