# Sound

## Command tables and native entries

**Observed.** The tables below use each of the nine sampled titles' own YSCM.
The three 481 titles have identical sound command definitions. So do the
three 555 titles. Their complete command tables need not otherwise match.
The 500 addresses refer to the executable with SHA-256 prefix
`d5c7579a122a`; the earlier complete 500 disassembly belongs to another build.

| YSTB | SOUND | SOUNDEND | SOUNDINFO | SOUND fields | SOUNDINFO fields |
| ---: | --- | --- | --- | ---: | ---: |
| 247 | `0x427310` | `0x427940` | `0x427af0` | 14 | 23 |
| 290 | `0x435084` | `0x435e64` | `0x4362b8` | 15 | 24 |
| 481 | `0x44fd10` | `0x450d70` | `0x450f14` | 14 | 24 |
| 500 | `0x43d810` | `0x43e4e4` | `0x43e66c` | 14 | 23 |
| 555 | `0x44dae0` | `0x44e9d0` | `0x44ebe4` | 14 | 24 |

**Observed.** SOUND's ordered argument names are:

- 247: `ID NO E FILE PLAY FADE START RESTART END LOOP VOLUME PAN PITCH SPEED`.
- 290: `ID NO E FILE PLAY PAUSE FADE START RESTART END LOOP VOLUME PAN PITCH SPEED`.
- 481, 500 and 555: `ID E FILE PLAY PAUSE FADE START RESTART END LOOP VOLUME PAN PITCH SPEED`.

**Observed.** SOUNDEND has `ID NO` in 247 and 290, and only `ID` in the other
versions. SOUNDINFO has the following names in table order:

- 247: `ID NO EXIST E PLAY VOLUME PAN PITCH FILE FILETYPE START RESTART END LOOP LOOPCOUNT TIME TOTALTIME CHANNEL BIT SAMPLING DATALEFT DATARIGHT LET`.
- 290: `ID NO EXIST E PLAY PAUSE VOLUME PAN PITCH FILE FILETYPE START RESTART END LOOP LOOPCOUNT TIME TOTALTIME CHANNEL BIT SAMPLING DATALEFT DATARIGHT LET`.
- 500: `ID EXIST E PLAY PAUSE VOLUME PAN PITCH FILE FILETYPE START RESTART END LOOP LOOPCOUNT TIME TOTALTIME CHANNEL BIT SAMPLING DATALEFT DATARIGHT LET`.
- 481 and 555: the 500 list with `CODEC` immediately before `LET`.

**Observed.** ID and FILE in SOUND, and ID in the other two commands, have
YSCM type code 1. All other sound arguments have type code 0. The integer
flags are listed below. ID, FILE and LET have flag 0. An argument's type code
and validation flag are separate bytes.

## Numeric arguments

**Observed (247, 290, 481, 500, 555).** Each title's YSCM argument record
contains a numeric validation flag. The shared argument decoder checks the
supplied values before the SOUND, SOUNDEND or SOUNDINFO handler can change
anything. Out-of-range values fail the command; they are not clamped.

| Argument domain | 247 flag | 290 / 500 flag | 481 / 555 flag | Check |
| --- | ---: | ---: | ---: | --- |
| START, RESTART, END | 0 | 0 | 0 | No numeric range check |
| FADE, LOOP | 1 | 1 | 1 | Signed 64-bit value >= 0 |
| NO (247 and 290 only) | 2 | 2 in 290 | Absent | Signed 64-bit value >= 1 |
| E, PLAY, PAUSE where present, query selectors | 3 | 3 | 3 | Unsigned low 32 bits <= 1 |
| VOLUME | 9 | 11 | 12 | Unsigned low 32 bits <= 256 |
| PAN, PITCH, SPEED | 11 | 13 | 14 | Unsigned low 32 bits <= 512 |

**Observed (247, 290, 481, 500, 555).** The bounded checks subtract the table's
minimum from the low DWORD and compare unsigned. They ignore the high DWORD.
For example, 4294967297 passes the E/PLAY/PAUSE range check. The subsequent
PLAY test still compares the complete 64-bit value with 1.

**Observed (247, 290, 481, 500, 555).** Floating operands convert to signed 64-bit integers
with x87 rounding set to truncate toward zero. With invalid-operation
exceptions masked, NaN and overflow produce the integer-indefinite value,
`i64::MIN`. The argument guard then tests that
integer. Numeric assignment tags are stored by the shared parser but are not
read by these sound handlers.

**Observed.** Native argument decoder locations are 247 `0x4134a0`,
290 `0x413ca0`, 481 `0x4297d5`, selected 500 `0x41cf3d` and
555 `0x4253d9`. The 247 min/max tables are `0x47f160/0x47f1c0`;
290 `0x4b05a0/0x4b0600`; 481 `0x5b65a0/0x5b6600`;
selected 500 `0x5845a0/0x584600`;
555 `0x59b5c0/0x59b620`. Floating-to-integer entries are
247 `0x4100e4`, 290 `0x411220`, 481 `0x426bf8`, selected 500 `0x41a5a4`
and 555 `0x420c18`.

## Names and groups

**Observed (247, 290, 481, 500, 555).** Sound IDs are case-sensitive bytes.
NO, where present, appends a dot and the complete signed 64-bit decimal
number before path normalization. A leading colon selects the root; the
following slash is optional. A leading slash alone remains relative to the
current sound directory. Backslash is an ordinary ID byte. Repeated slashes
are not generally collapsed. Terminal `.` and `..` are ordinary names;
directory controls depend on a following slash.

**Observed (247, 290, 555).** The current sound-directory string starts empty
in 247 and as `S0` in 290 and 555. The corresponding builtins are `$64`,
`$66` and `$129`. **Observed (481, 500).** Their directories also start as
`S0`, exposed by `$129` and `$77`. Ordinary LET rejects writes to these
builtins. Sound commands do not change the current directory.

**Observed (247).** SOUND rejects an ID that selects a group, even without
FILE. **Observed (290, 481, 500, 555).** An absent ordinary leaf needs FILE
to be created. A missing group can be created without FILE, but creating a
new group with FILE fails. An existing group's FILE follows the ordinary
load path. SOUNDEND deletes a group and its descendants. The lookup compares
the group bit (290 `0x41b995`, 481 `0x4147a9`, 500 `0x423d6d`, 555
`0x40ca7d`), so a leaf and a group with one name are two objects. The engine has
dynamically allocated named sound objects; its command-ring capacity is
not a count of playback channels. No native BGM/voice/effect enum was found
on these paths; scripts choose IDs and groups for those roles.

**Observed (247, 290, 481, 500, 555).** Creating an object does not create its
parent groups. A missing parent is diagnostic `0x18786`, and SOUND returns -1
without a new object (247 `0x405094`, 290 `0x4461e6`, 481 `0x46302c`,
555 `0x463684`).

**Observed.** Command-ring sizes are 256 in 247, 2048 in 290 and 1024 in
481, 500 and 555. Advancing the write index onto the read index reports
native diagnostic `0x1ae78`.

**Observed (247, 290, 481, 500, 555).** Successful sound initialization also
creates a private leaf named `YU-RIS_SYSTEM_MUTE_999999999` in 247 and
`ROOT` in later versions. FILE is one space, FILETYPE 2, volume 2 and
playback unlimited. Initialization does not look up a game asset.
247, 290 and selected 500 embed stereo PCM WAV data at 44100 Hz,
16 bits and 468 frames; TOTALTIME truncates to 10 ms. 481 and
555 construct mono 8000 Hz, 8-bit WAV data with 4000 silent frames
(500 ms). Native initialization sites are 247 `0x43013a`, 290 `0x446936`,
481 `0x461178`, selected 500 `0x44f487` and 555 `0x464ee8`.
These are reserved-source properties, not defaults for ordinary files.

The private UID survives FILE replacement. Resource lookup still supplies
the new filename and kind. WAV kind loads the private RIFF bytes even when
the external WAV header is invalid. 247 loads a real Ogg source for Ogg
kind, then returns to the private bytes if FILE changes back to WAV.
From 290 onward, Ogg kind instead sends the private RIFF to the Ogg
metadata loader and fails. 555 retains its old duration/format/CODEC,
with END and TIME zero; its occupied source also blocks later WAV/PLAY
requests. Legacy versions report a fatal decode error.
SOUNDEND deletes the UID. Recreating the same name creates an ordinary
node that loads the supplied game asset.

## Parameters and execution order

**Observed.** Argument evaluation and validation precede the sound handler's
state changes. Handler order is FILE,
E, START, RESTART, END, LOOP, PAN, PITCH, SPEED where dispatched, VOLUME,
PLAY, PAUSE where supported. Operand order in the script does not change it.
SPEED is validated but not dispatched in 247 and 500. Its worker is an empty
operation in 290, 481 and 555. It does not implement time stretching.

| Field | Native value and default | When it acts |
| --- | --- | --- |
| E | Initial 1; signed DWORD in 247, signed byte in later layouts | Changes the named object's own flag; does not itself reset playback time |
| FILE | Absent means no replacement | Existing playback is stopped before replacement lookup; a missing replacement and a decoder error have different results |
| PLAY | Full i64 exactly 1 requests playback; other values that pass validation request stop | Absent leaves the playback request unchanged |
| PAUSE | Absent in 247; full i64 exactly 1 pauses, other permitted values resume | Runs after PLAY; a group's own query flag differs from its descendants' physical pause |
| FADE | Default 0; low signed DWORD in milliseconds | Read with PLAY; alone it has no effect |
| START | Load/reset default 0; low signed DWORD | Sets the next start position rather than seeking immediately |
| RESTART | Load/reset default 0; low signed DWORD | Sets the loop return position |
| END | Load default is TOTALTIME's low signed DWORD | Values above TOTALTIME are clamped; negative values are not raised to zero |
| LOOP | Initial 0; low signed DWORD | 0 repeats indefinitely; positive N is the total number of plays, not N additional repeats |
| VOLUME | Initial current/target/reference 256 | Without PLAY, writes all three; with PLAY, saves the old target as reference and writes the new target |
| PAN | Initial/load default 256 | Stored for the named object when a source is loaded |
| PITCH | Initial 0, load default 256 | Stored for the named object when a source is loaded |
| SPEED | Validated numeric value | No resulting speed change in the sampled native handlers |

**Observed (481, 500, 555).** START and RESTART at or beyond TOTALTIME reset
to zero; negative values remain negative. **Observed (247, 290).** Their
START/RESTART setters do not apply this newer upper-bound reset.
**Observed.** In all five versions these writes, END, LOOP, PAN and PITCH are
ignored while native playback state is zero. 247 also ignores VOLUME there,
with and without PLAY, and the volume that E queues (`0x40efb8`, `0x40f008`).

**Observed.** The first PLAY from loaded state 1 resets START to zero when
START is at or beyond END in 481, 500 and 555. 247 and 290 preserve the
stored START. Their decoder may reach EOF and loop to RESTART without
rewriting START.

**Observed (481, 500).** FILE, PLAY=1 and PAUSE wait for their queued
operation to complete. Most other fields are queued asynchronously.
SOUNDINFO takes the shared lock without flushing the queue. A query
immediately after a command can therefore race the sound thread.

**Observed.** PLAY during state 4 first cleans up that playback. In
247/290, the worker retains the fade-out target. In 481/500/555 it swaps
origin and target. The helper then returns zero. Dispatchers in
247/290/481/500 retain that queue item, retry in state 0, and only then
acknowledge the synchronous PLAY. 555 acknowledges it immediately without
retry, leaving PLAY zero until another PLAY command. Thus the helper's
zero return is not itself the synchronous command's result. With volume
173 before STOP and no new VOLUME, the retried 247/290 target is zero;
the 481/500 target is 173. 555 retains 173 for the next separate PLAY.

## Queries

**Observed.** SOUNDINFO with no query selector leaves LET unchanged when
the named node exists, including a group or an empty FILETYPE-0 node.
A missing node writes the destination's numeric zero or empty string.

**Observed.** Omitting LET selects raw variable metadata 0, flat cell 0.
The sampled variable tables in all five versions declare an integer array
`[2, 8]` there.
Numeric queries write this shadow storage; ordinary `@0` reads the calendar
instead. FILE needs a string destination, so it faults with that integer
array. With a declared string slot 0, FILE writes the filename and a missing
node writes an empty string. An existing node's numeric result still faults
with that string destination, including a real result of zero.
Result setters check flat bounds before type and their callers ignore
an out-of-bounds return. Queries still run before a result is discarded.
If a synthetic script has no slot-0 declaration, both numeric and string
results are discarded after the query.

**Observed.** Query selection tests presence, including selector value 0.
EXIST, E, PLAY, PAUSE where present, VOLUME, PAN and PITCH short-circuit in
that order. Later fields all run in order and can overwrite the same LET:
FILETYPE, FILE, START, RESTART, END, LOOP, LOOPCOUNT, TIME, TOTALTIME,
CHANNEL, BIT, SAMPLING, DATALEFT, DATARIGHT, CODEC where present.

| Query | Native result |
| --- | --- |
| EXIST | 1 when stored FILETYPE > 0, even after playback ends; a newly created empty group returns 0 |
| E | Own stored enable flag; 247 returns 0 when FILETYPE is 0 |
| PLAY | 1 for native states 2 through 4, including fades and paused playback |
| PAUSE | Own stored pause byte, not the OR of ancestor flags |
| VOLUME | Current interpolated value, not the target; 247 returns 0 without FILETYPE |
| PAN, PITCH | Own stored values; 247 returns 0 without FILETYPE |
| FILE | Stored resolved filename bytes up to NUL |
| FILETYPE | 1 Vorbis, 2 WAV; retained when playback ends |
| START, RESTART, END | Stored signed DWORD milliseconds |
| LOOP, LOOPCOUNT | Desired play count and completed-boundary count |
| TIME | Signed accumulated source bytes * 1000 / PCM bytes per second, truncated toward zero; 0 for a zero denominator |
| TOTALTIME | Stored signed 64-bit milliseconds |
| CHANNEL, BIT, SAMPLING | Source channel count, bit depth and sample rate; Ogg output uses 16 bits |
| DATALEFT, DATARIGHT (247, 290, 500) | Both return the stored PCM bytes per second, not amplitude |
| DATALEFT, DATARIGHT (481, 555) | Absolute instantaneous source sample before gain, or -1 without a playback buffer |
| CODEC (481, 555) | 0 PCM WAV, 1 Vorbis, 2 ACM-converted WAV |

**Observed (481, 555).** Sample queries accept mono/stereo 8/16-bit PCM.
8-bit samples first subtract 128. The final absolute value narrows to signed
16 bits, so -32768 remains -32768. The padding after the last pass is the
byte zero for 8-bit sources too (555 `0x41e488` and `0x41e62b`), which DATA
reads as 128. The stereo 16-bit DATARIGHT path reads
at byte offset 4, beyond the one-frame lock, rather than offset 2. An
interior buffer position therefore reads the next frame's left sample.
The physical end-of-buffer case remains a runtime-dependent read.

**Observed (481, 555).** TIME reads the worker's accumulated counter.
DATA queries obtain the DirectSound cursor at the instant of the query;
reading DATA does not refresh TIME or flush queued commands.
**Inferred: host contract.** `SoundPosition` carries `time_bytes` and a
separate source mapping, `SourceByte`, `Silence` or `Unavailable`. The
worker samples only `time_bytes`. Each DATA query takes a fresh source
mapping. The host resolves loop and padding boundaries; a source offset
is never reduced modulo the virtual ring size. `None` selects the
deterministic virtual worker and its source spans.

## Clocks, fades and loops

**Observed.** Sound workers use `timeGetTime`, separate from caption-
compensated script game time. The older worker sleeps 20 ms. The sampled
481, 500 and 555 workers sleep 3 ms with pending queue entries and 20 ms while
idle (555 `0x41c725` and `0x41c72f`). One iteration consumes the queue, then
runs all fades, all natural ends and all refills. TIME moves only in the
natural-end step, so a sound that a fade or a command ended keeps the time
of its last one. Native states are 0 unloaded, 1 ready, 2 fading in/changing level,
3 playing and 4 fading out. Loading does not automatically play.

**Observed.** Fades use a wrapping signed 32-bit slope:
`((target - origin) << 10) / FADE`, with division toward zero. FADE=0 skips
the division; it does not directly finish the fade. Updates compute
`origin + trunc(elapsed * slope / 1024)` with wrapping multiplication and
clamp when the result crosses the target in the slope's direction. A zero
slope is significant: 0 to 1 over 5000 ms does not advance, while 1 to 0
with that zero slope satisfies the nonnegative completion comparison.

**Observed (481, 500, 555).** Natural completion clears desired LOOP,
LOOPCOUNT and TIME, unloads the buffer and retains source metadata.
Fade-out completion resets current/target/reference volume to 256.
**Observed (247, 290).** Their LOOPCOUNT is not reset by the inspected
load/play paths and their fade-out retains volume 0. All versions compare
the incremented loop count for equality with the requested count.

**Observed (481/555 versus 290/500).** Pausing stops playback buffers without
changing the own PLAY state. 290 and 500 clear START and RESTART on pause;
resume derives START from saved time and restores END to TOTALTIME.
481 and 555 preserve custom END and RESTART through this path.
Ancestor pause can stop a child buffer while that child's PAUSE query
remains zero. Fade updates inspect the object's own pause flag and the
global pause flag; ancestor-only pause does not freeze the child's fade.

**Observed.** A pause counts the cursor's movement before it releases the
buffer. A resume in 481, 500 and 555 starts at zero when the saved time is
at or beyond END (500 `0x417d71`); 290 keeps it, and the seek's bound applies.
An object's own pause stops its position and refills but not a buffer that
PLAY started afterwards. PLAY does not clear the stored pause time, so a
later resume moves the fade's start by the time since that pause. A resume
whose buffer already exists fails: 555 ignores the failure after it has
cleared the position (`0x41cb4d..0x41cbb9`), and the older workers report it.
A resume clears the position and the decoded bytes that are left over before
it loads the source (555 `0x41cb4d..0x41cba4`). A failure keeps this, and a
buffer failure has set END to TOTALTIME as well.
A failed resume ends the whole recursive visit (555 `0x41c8e8`), so the rest
of a group stays paused.
**Host policy.** The VM rebuilds that buffer in the older versions.

**Observed.** The worker visits a group's objects recursively, in creation
order, or in reverse order in 290. Natural end and refill return from the
whole list at a playing object without a buffer whose own pause flag is clear
(555 `0x46ac4c` and `0x41dc6b`), and the caller ignores that result. Ancestor
pause therefore also stops the siblings behind a paused sound that start
during the pause, with everything below them.

**Observed.** The streaming ring holds one second of source PCM in 481
and 555, and two seconds in 247, 290 and selected 500. Fresh playback
prefills one half. Refill switches halves only when the cursor is strictly
on the opposite side; equality with the half boundary does not refill.
The native worker may run its first refill in the same iteration as PLAY.

**Observed.** A logical loop boundary adjusts TIME and the loop counter
without seeking the physical ring cursor. The decoder's loop first resets
RESTART to zero when it is at or beyond END, only in 481, 500 and 555 (555
`0x41e5e7`). Its seek then replaces a time at or beyond TOTALTIME by
TOTALTIME - 10, as PLAY's seek does (247 `0x40fd40` and `0x40f94c`). The
boundary itself sets TIME to RESTART unchanged. **Derived.** The virtual cursor
keeps its fractional source frames across these boundaries. A real seek
starts a new physical position and clears that fraction.

**Observed.** The decoder counts the bytes since the start of the source, with
padding before a negative START. A seek sets the count to
`trunc0(time * byte_rate / 1000)` and reads from the last whole frame at or
before it. Each read takes 4096 bytes, or the whole frames before
`trunc0(END * byte_rate / 1000)` when the count is within 4096 bytes of it. A
pass that starts off a frame therefore ends up to one frame early (555
`0x41e547..0x41e56b`). Vorbis treats fewer than 32 bytes as the end. It seeks
with `ov_time_seek(time / 1000.0)`, which multiplies by the rate again and
truncates (247 `0x40fa38`, 290 `0x40f3d6`, 481 `0x424476`, 500 `0x419212`,
555 `0x41e2c2`); 350 ms at 44100 Hz is frame 15434.

**Observed (247, 290, 481, 500, 555).** The frequency request is
`rate + trunc0(wrap_i32((pitch - 256) * trunc0(rate / 2)) / 256)`,
with a wrapping i32 addition. The helper substitutes 256 for a pitch outside
0..512 without changing its stored query value. The two divisions truncate
toward zero separately. For rate 44100 and pitch 257, the request is 44186 Hz.
The corresponding helpers are `0x40f1c4`, `0x40e9b8`, `0x4239fc`,
`0x4187c0` and `0x41d84c`. PITCH calls them on the current buffer, and a
resume on the buffer that it builds (290 `0x40dc93`, 481 `0x422deb`,
500 `0x417deb`, 555 `0x41cc3b`). PLAY from state 0 builds a buffer without
calling them, so a replay runs at the source's rate while the PITCH query
keeps its value. The virtual cursor follows the buffer. DirectSound failure
handling and output resampling belong to the next stage.

## Files, configuration and decoding

**Observed.** 247 has no four sound-extension bytes in YSCF. It tries the
given name, then appends `.wav`, then `.ogg`, even to an existing suffix.
Later versions recognize explicit WAV/Ogg extensions and otherwise try
the first two configured sound slots. 290 maps slot code 1 to WAV and 2 to
Ogg. 481, 500 and 555 map 1 to Ogg and 2 to WAV. The other two copied
slot bytes have no reader in the inspected lookup code.

**Observed (247, 290).** An empty FILE still reaches extension lookup.
290 normalizes internal parent components before looking up the resource
(`0x4158c7..0x4158d2`); repeated slashes before `../` do not prevent the
parent component from being removed.

**Observed (290, 481, 500, 555).** Resource locators search registered
resource lists before their loose-file and pack alternatives. Their mode
flag chooses the order of the latter two. 247's locator checks loose files
then packs, skipping loose files for a nonzero mode. 247/290/481 standalone
initialization selects loose files first. 555 also uses its
configuration/mode flags to choose priority.
**Inferred (selected 500).** The CLI uses the standalone loose-first mode;
the locator's conditional branches are confirmed, but the initial mode
writer's complete provenance has not been audited.

**Observed.**
247 rejects duplicate packed names. Later versions recognize update packs
1 through 9, append them in ascending order and let a later update replace
an earlier exact name; duplicate names in ordinary packs still fail.

**Observed.** The device request is the low byte at YSCF offset `0x24` in
247 and `0x30` in later layouts. Values 1 and 2 request initialization.
`@4` reports the initialization result; it is not an audio-file-valid flag.
A failed lookup is distinct from a failed decoder. Legacy worker decode
failures display a diagnostic and request termination. 555 ignores the
queued load failure and can retain FILETYPE with playback state zero.
An existing resource whose archive kind is neither WAV nor Vorbis is a
command error in every version, including 555. It does not enter 555's
codec-failure recovery path.

**Observed (555).** A failed metadata load leaves its source allocation in
state 0. Another FILE can change the name/type and reset the control fields,
but the occupied-source guard rejects the load before replacing the old
duration or format. PLAY also stops at that guard. SOUNDEND and a new node
allow a fresh load. The VM records this state without retaining invalid PCM
or reproducing the native allocation leak.

A late buffer-prepare failure after a successful FILE leaves state 1 ready.
PLAY can retry; a later FILE can release that source and replace it. A late
failure during a state-0 reload instead leaves state 0 with an occupied
source. Its metadata may already have been refreshed, including END.
Subsequent FILE requests reset END to zero but cannot replace the metadata.
Host I/O errors remain separate VM faults.

**Observed.** Ordinary LET rejects writes to `@4`, as it does to the
versioned sound-directory string. The audited numeric/string getter and
ordinary numeric writer tables expose no additional sound master-volume
slot. Scripts control their named groups through E and VOLUME; a group's
gain update does not overwrite its descendants' stored VOLUME queries.

**Observed.** Native Vorbis is statically linked in the inspected
executables. The loader requires a seekable file with exactly one logical
stream. Audited metadata/read/seek paths do not read Vorbis loop comments;
the loop controls above determine playback. **Derived.** Loop comments do
not drive looping on those paths.

**Observed.** Native PCM conversion reads f32 Vorbis output, multiplies by
32768, converts with x87 FISTP and clips to [-32768, 32767]. **Derived.**
Under the thread's default nearest rounding, halfway values round to even.
This is a static derivation, not an original-runtime sample comparison.

**Observed (481).** The native synthesis function `0x484976` subtracts
samples beyond a packet's final EOS granule from its available PCM count
at `0x484e51` and `0x484edd`. The PCM reader `0x484f00` exposes only the
remaining count. **Derived.** A reference decoder's extra PCM after that
granule must not extend the engine's duration or output.

**Derived from the public Vorbis I specification.** The host decoder
handles both floors, all three residues, coupling, short/long windows,
continued Ogg packets, chained logical streams and final granule trimming.
Generic decoding supports chains even though the native game loader
rejects them. End-of-packet is nominal in some floor/residue steps; it does
not make every shortened audio packet invalid. Header/setup truncation,
container inconsistency and invalid framed indices return errors.
[Vorbis I specification](https://xiph.org/vorbis/doc/Vorbis_I_spec.html).

**Inferred: decoder resource limits.** Encoded input is capped at 512 MiB.
Decoded output is capped at 134,217,728 interleaved samples across all
logical streams in one file. Large codebook arrays share an input-derived
budget capped at 64 MiB. Huffman trees are checked before allocation and
reserve their complete-tree size without a temporary symbol list.
These are host validation policies, not measured native allocation limits.

**Observed (555).** Seekable open `0x485e17`, stream-length discovery
`0x486371` and read `0x48761e` accept a complete physical EOF without an
EOS-marked page. Native packet extraction `0x575ba4` exposes only completed
packets; physical EOF reaches the reader's normal zero-length return at
`0x487678`, leaving an unfinished final packet unconsumed. **Derived.**
The host retains that completed prefix without inventing missing PCM.

**Observed (555, open `0x4859ca` and read `0x48761e` emulated alone on
synthetic streams).** Bytes outside pages are skipped, including after the
last one. A truncated last page, an EOS page without a packet and an EOS
page's unfinished packet all end the stream. A packet that ends before its
mode is complete adds nothing. Granules only move the position, except
that the first one trims the start of its block and an EOS one trims the
end of its block, unless its page leaves a packet unfinished. Neither
reaches past that block, and neither adds frames. A packet without audio
forgets the position. A long block is shaped by its neighbors' sizes.

A bad CRC or a missing page opens, but the read that meets it returns -3,
which the caller `0x41e17a` treats as an error. **Host policy.** Such a file
is invalid as a whole, as are inconsistent continuation flags, multiplexed
streams and streams without any frame. `TOTALTIME` counts the frames that
can be read.

## Text and voice metadata

**Observed.** The sampled TEXT tables contain no native voice-binding or
voice-wait argument. The inspected TEXT and WORD producers and their text
buffer reset helpers do not call the sound subsystem. Scripts issue
SOUND/SOUNDINFO to coordinate voice playback.
From 290 onward RETURNCODE stores NEXTVOICE from its second DWORD;
TASKINFO reads that stored signed value. It is independent of current
playback, not a search for a future SOUND command. 247 has no NEXTVOICE
operand. See [the text VM](vm.md).

## Open

**Inferred: deterministic scheduling.** Headless playback uses a separate
virtual audio clock. A synchronous command only consumes the queue, unless
20 ms have passed since the last complete iteration. The clock
takes positive virtual game-clock deltas and adds
one millisecond per 1024 instructions without a yield while sound work is
pending, and more after each 500 of those, so that a loop without WAIT sees
the end of a long sound before the instruction budget ends. It does not advance `@1` or the rendering clock. The virtual
worker consumes queued operations at fixed 3/20 ms update points and
synchronous command barriers. Live operation uses host system time.
Native OS scheduling and the first DirectSound cursor value are not
deterministic. These virtual update points are a replay policy. A wait of
ten seconds or more runs each sound by itself and skips whole periods of its
state, with the same result as running every update. Beyond 46 hours without
such a period, only the time and the loop count stay exact. The existing
instruction budget still applies to a busy loop without dialogue or choices;
sound progress and the reserved ROOT leaf do not reset that limit.
Synchronous virtual barriers fold the pre-555 zero-return retries into
completion, preserving the final state and target rules without reproducing
the OS sleep or intervening thread updates.

**Inferred: virtual Vorbis read sizes.** The virtual streaming buffer stores
source-byte intervals and silent padding, rather than a second PCM copy.
WAV copies follow the native byte extents. Virtual Vorbis prefill returns
up to the requested 4096 decoded bytes per read. The original `ov_read`
can return less at a decoded packet boundary. Its exact overshoot/carry and
the first loop-boundary latch can therefore differ from this virtual
policy when END or RESTART changes during prefetch. No original-runtime
packet-read sequence has been measured.

**Observed.** When `../` removes everything and nothing follows, the first
byte of the path stays in the buffer, so the name is that one byte.

**Inferred: undefined native reads.** Modern missing or empty sound IDs
return a VM fault instead of reproducing null or preceding-byte reads.
A one-byte component before `../` makes the original step in front of its
name buffer; the VM stops at the buffer's start.
FILE builds the buffer, and the VM assumes that DirectSound zeroes it: DATA
before PLAY is 0, or 128 for an 8-bit source. DATA beyond the available
source returns -1. This does not establish the split lock or a stereo16
right read at the physical ring's last frame. Native division overflow also becomes
a VM fault. A virtual loop that cannot produce any PCM frames also faults.
END can move before the decoder's position. The original WAV reader then
copies a negative length; the VM treats that as the end of the source.
A failed resume during the padding before a negative START leaves the
decoder's count behind its source. The original WAV reader then copies the
memory after the file (555 `0x41e58f`); the VM supplies no sample there. A
Vorbis source ends.
An explicit non-variable LET also faults; the native expression parser can
otherwise leave a stale destination. For an invalid array axis whose computed
flat index is still valid, the VM retains its strict array-index fault.
It does not reproduce an unverified native alias between array cells.

**Inferred: filesystem host scope.** The CLI reads game-root loose files
and registered YPF files under `pac`. Native internal resource tables,
memory resources, embedded EXE resources and additional pack-root
registration have no entry point in this host. Ordinary archive-name
collisions fail when the affected sound is first requested; the original
detects them during initialization. Cached sources are assumed immutable.
The virtual device reports enabled for a positive signed configuration
request byte. It opens no physical sound device.
The asset interface still probes replacement headers. A private WAV UID
ignores that WAV codec result; host I/O errors remain VM faults.
Sound paths may contain parent components that stay within the game root.
The host validates the complete CP932 input before removing components.
Absolute paths, root escapes, colons and NUL bytes remain errors.

**Open.** PCM quantization uses the platform's default nearest-even x87
rounding as a static derivation. The original worker control word has
not been measured. Non-ASCII resource-name comparison can depend on the
native CRT locale. General INFO result writes to system string slots need
separate auditing; ordinary LET's restrictions do not prove their rules.
Audible mixing, device output and window suspension belong to the next
sound stage. No audible output is implemented here.

**Observed.** All corpus WAV files use PCM tag 1. The selected 500 native
loader rejects non-PCM WAV; the other four inspected versions can use ACM.
**Open.** ACM conversion is not implemented. The generic audio API also
decodes wider PCM and IEEE-float WAV. The CLI has not matched the native
version-specific load and CODEC rules for these supplemental formats.
Its native WAV compatibility claim is limited to the sampled PCM formats.

**Observed (247 `0x40e964`, 555 `0x41d758`).** The WAV reader takes the
first format and data chunks inside the RIFF length and stops there. It
does not compare that length with the file or read the byte rate.
**Host policy.** Chunks before that point must fit in the file, the block
alignment must match, and data ending inside a frame loses that frame.
