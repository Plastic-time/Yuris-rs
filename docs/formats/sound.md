# Sound

Native addresses use the [build defaults](README.md#executables-behind-the-addresses).
All 500 addresses on this page refer to euphoria disc. Unless another build
is named, 555 addresses and failure rules refer to Drapri. Neko-nin disc and
Steam have a different queue-completion rule, described below.

## Command tables and native entries

**Observed.** The tables below use each of the nine sampled titles' own YSCM.
The three 481 titles have identical sound command definitions. So do the
three 555 titles. Their complete command tables need not otherwise match.
The 500 addresses refer to the executable with SHA-256 prefix
`d5c7579a122a`. The 1.02 update is a separate build; its addresses must not
be substituted here.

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

**Observed and open (555).** Drapri guards the inspected handler and worker
critical sections with its execution-mode value at `0x8726ec`; Neko-nin
enters them unconditionally. The inspected queue emission and field order
are unchanged by those guards. A lock does not flush pending operations,
so it does not make SOUNDINFO observe a later worker update. The complete
mode-zero scheduling and shared-state mapping remain open. These lock
differences alone do not establish identical query values or playback
ordering; queue completion has the separate difference below.

**Observed.** PLAY during state 4 first cleans up that playback. In
247/290, the worker retains the fade-out target. In 481/500/555 it swaps
origin and target. The helper then returns zero. Dispatchers in
247/290/481/500 and both Neko-nin 555 builds retain that queue item, retry
in state 0, and only then acknowledge the synchronous PLAY. Drapri and
Sacrifice Villains acknowledge it immediately without retry, leaving PLAY
zero until another PLAY command. Thus the helper's
zero return is not itself the synchronous command's result. With volume
173 before STOP and no new VOLUME, the retried 247/290 target is zero;
the 481/500/Neko-nin target is 173. Drapri and Sacrifice retain 173 for
the next separate PLAY.

### Queue completion within 555

**Observed.** Drapri `0x41d8a0` and Sacrifice Villains `0x41d8a0` write
ACK and advance after an operation returns, regardless of its result.
Neko-nin disc and Steam `0x419df4` retain the queue head on zero and end
that consume pass. Operations behind it cannot execute until a later
pass completes that head. Positive results write ACK and advance.
A stand-in returning -1, 0 or 1 to the original consumers confirms their
actual ACK and index writes. This probe does not execute a codec or device.

The operation table has the following normal zero-return paths. Addresses
are Drapri / Neko-nin disc; Steam uses the same listed operation entries
except STOP, which is at `0x46b674`.

| Slot | Operation | Entries | Zero with a non-null queued object |
| ---: | --- | --- | --- |
| 1 | FILE | `0x41e84c / 0x41ad50` | Existing nonzero playback state is cleaned up first. |
| 2 | PLAY | `0x41ea70 / 0x41b0d8` | State 4 is cleaned up; an unsupported state also falls through to zero. |
| 3 | PAUSE | `0x41f1b0 / 0x41b818` | None; a successful recursive helper is converted to 1. |
| 4 | STOP (`PLAY=0`) | `0x46ae50 / 0x46c508` | None; normal exits return 1. |
| 5 | VOLUME | `0x41f23c / 0x41b8a4` | None. |
| 6 | Target volume | `0x41f284 / 0x41b8ec` | None. |
| 7 | LOOP | `0x41f2bc / 0x41b924` | None. |
| 8 | END | `0x41f3b8 / 0x41ba20` | None. |
| 9 | START | `0x41f2f8 / 0x41b960` | None. |
| 10 | RESTART | `0x41f358 / 0x41b9c0` | None. |
| 11 | PAN | `0x41f420 / 0x41ba88` | None. |
| 12 | PITCH | `0x41f470 / 0x41bad8` | None. |
| 13 | SPEED | `0x41f4c0 / 0x41bb28` | None. |
| 14 | Clear FILE | `0x41f4d8 / 0x41bb40` | None. |

**Observed and derived.** All slots except STOP also have a null-object
zero exit. The consumer checks that pointer first, acknowledges a null
entry and skips the operation call. Those exits therefore do not retain
an ordinary queue head. SOUND FILE first queues slot 14 and waits for state
zero before it queues slot 1 (Neko-nin `0x44de6c..0x44e041`). Its ordinary
replacement path does not exercise slot 1's nonzero-state retry. A PLAY
from state 4 does exercise slot 2's zero result and delays all following
operations until its state-0 retry succeeds.

**Host implementation.** PLAY retry is selected from its own unique
instruction feature. Each executable is read once per asset context. Only one
with a 555 text outline counts: Neko-nin and Sacrifice Villains come with a
481 installer, which retries. An executable that cannot be opened is skipped.
The value is captured when VM or live sound
state is created. Missing or ambiguous evidence retains Drapri's 555 rule
and adds a coverage entry. Other versions retain their existing rules.
**Open.** Exact native 3 ms retry timing, abnormal playback-state bytes and
the complete device/decoder failure paths are not reproduced by this change.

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
deterministic virtual worker and its source spans. A DATA query moves that
worker's cursor to the time of the query, too.

## Clocks, fades and loops

**Observed.** Sound workers use `timeGetTime`, separate from caption-
compensated script game time. The older worker sleeps 20 ms (247 `0x40d715`,
290 `0x40d7f1`). The sampled 481, 500 and 555 workers read the queue before
they sleep: 3 ms with pending entries and 20 ms without (481
`0x4225ed..0x422604`, 500 `0x4178b1..0x4178ca`, 555 `0x41c6ed..0x41c731`).
Nothing wakes a sleeping worker, so an operation that no command waits for
is consumed at the next pass, at its usual time (derived). Every iteration consumes the
queue, then runs all fades, all natural ends and all refills, whatever it
consumed (247 `0x40d688..0x40d69f`, 290 `0x40d852..0x40d8d8`, 481
`0x422698..0x42289e`, 500 `0x41795c..0x4179e2`, euphoria 1.02
`0x417a58..0x417ade`, 555 `0x41c7cd..0x41c7f6`). TIME moves only in the
natural-end step, so a sound that a fade or a command ended keeps the time
of its last one. Native states are 0 unloaded, 1 ready, 2 fading in/changing level,
3 playing and 4 fading out. Loading does not automatically play.

**Observed.** PLAY=1 and PAUSE wait for the pass that consumes them. FILE
checks the state first and queues a clear only for an object that plays
(555 `0x44db7c`). SOUNDEND queues a clear for every object it frees and then
checks the state (247 `0x427a12..0x427a24`, 290 `0x43621f..0x436270`, 481
`0x450e5f..0x450ec9`, 500 `0x43e5d3..0x43e624`, 555 `0x44eab4..0x44eb43`).
Both wait for state zero only when it was not zero (FILE: 247 `0x4274bc`, 290
`0x435202`, 481 `0x44fe32`, 500 `0x43d915`, 555 `0x44dc18`; SOUNDEND: 247
`0x427a26`, 290 `0x436274`, 481 `0x450ecb`, 500 `0x43e626`, 555
`0x44eb45`). The pass that consumes the clear sets state zero and then runs
its fades for the objects that still play. A clear that nothing waits for
stays queued for the next pass, like any other such operation. SOUNDEND
clears each child before its group, in list order. FILE then waits for its
load in another pass (247 `0x42766d`, 290 `0x43531c`, 481 `0x44ff69`, 500
`0x43da31`, 555 `0x44dd95`). A PLAY that a dispatcher retains at the head of
the queue completes one pass later.

**Derived.** A command that waits for its operation also waits for the rest
of that iteration. The script thread reads the acknowledgement or the state
without the lock (555 `0x44e563`, `0x44dc23`), so it can go on while the
worker finishes the pass. A later SOUND or SOUNDINFO takes the lock, so a
script cannot tell the difference. A new PLAY has written the start level of
its fade before the script can query it.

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
cleared the position (`0x41cb4d..0x41cbb9`). The older resumes return -10500
in 290 and 500 and -1060 in 481 (290 `0x40e6d3..0x40e6dc`, 481
`0x423116..0x42311f`, 500 `0x418529..0x418536`). The worker then shows the
code in a message box, requests termination and exits (500
`0x417965..0x4179cd`). A script reaches this with FILE, PAUSE=1, PLAY=1 and
PAUSE=0, because PLAY on a paused object keeps the buffer that FILE created.
A resume clears the position and the decoded bytes that are left over before
it loads the source (555 `0x41cb4d..0x41cba4`). A failure keeps this, and a
buffer failure has set END to TOTALTIME as well.
A failed resume ends the whole recursive visit (555 `0x41c8e8`), so the rest
of a group stays paused.
**Host policy.** The VM rebuilds that buffer in the older versions, keeps
its worker running and plays the sound from its saved time.

**Observed.** The worker visits a group's objects recursively, in creation
order, or in reverse order in 247 and 290. Natural end and refill return from the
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
keeps its value. The virtual cursor follows the buffer. The output host retains
the accepted frequency; its offline resampling policy is described below.

## Software output and native buffer controls

**Observed, static evidence.** Device initialization is at 247 `0x431c70`,
290 `0x448a64`, 481 `0x466b10`, selected 500 `0x452388` and 555 `0x46ab90`.
Each uses `DirectSoundCreate(NULL, ..., NULL)` and cooperative level 2
(`DSSCL_PRIORITY`). 247, 290 and 500 also call GetCaps with size `0x60`.
The inspected initialization, source constructors and device references
create secondary buffers; they do not create a primary buffer or call
SetFormat. This does not identify the system's output format.

**Observed.** The secondary descriptors have size `0x14`, reserved zero,
outer unknown NULL and flags `0x180e8`: LOCSOFTWARE, CTRLFREQUENCY, CTRLPAN,
CTRLVOLUME, GLOBALFOCUS and GETCURRENTPOSITION2. Their source PCM format
supplies channels, rate and width. Vorbis uses 16 bits. The ring contains
one second of PCM in 481/555 and two seconds in 247/290/500. Constructors:

| Version | Vorbis | WAV or shared PCM constructor |
| ---: | --- | --- |
| 247 | `0x40daa3` | `0x40e7ab` |
| 290 | `0x40de3f` | `0x40e606` |
| 481 | `0x422e98` | `0x42304d` |
| 500 | `0x417e98` | `0x418194` |
| 555 | `0x41cce8` | `0x41ce9d` |

247/290 Vorbis constructors write WAVEFORMATEX cbSize `0x12`; their WAV
constructors write zero. The shared 481/555 PCM constructors write zero.

**Observed.** Volume conversion is a calculation, not a table. Zero gives
`-10000`. Other signed values pass through `log10(v * (1/256))`, then
multiply by 40 and 100. FISTP explicitly truncates toward zero; the result
is clamped to `[-10000, 0]`. Invalid floating conversion yields the x87
integer-indefinite value before that clamp. For ordinary nonnegative input,
this is `clamp(trunc0(4000 * log10(v/256)), -10000, 0)`.
Examples: 1, 2, 64, 128, 173, 255, 256 give -9632, -8428, -2408, -1204,
-680, -6, 0. The conversion helpers are `0x40f394`, `0x410a44`,
`0x4251e4`, `0x419e04` and `0x41ef6c`, in version order.

**Observed.** 247 applies its own E, with zero forcing mute. Later versions
have two different paths. A complete node factor takes current volume only
when its E equals 1, recursively multiplies its parent's factor, wraps each
i32 multiplication and arithmetic-shifts right by 8 after each level.
Applying an update to a leaf multiplies the passed value by its parent's
factor and omits the leaf's own E. Applying an update to a group recursively
refreshes its children using their complete factors. It does not update the
group's own buffer. Consequently a leaf E change can send nonzero volume;
a subsequent ancestor refresh includes that leaf's E. Group updates leave
descendants' queried current volumes unchanged.

**Observed.** Immediate volume first writes current/target/reference, then
applies the update. Target-only volume does not call SetVolume. A fade
applies the newly calculated value before writing current. Group refresh
therefore reads that group's previous current, and a child fade later in
the same traversal can issue another volume call using the new parent.
Fades visit parent, children, then siblings, reversing sibling creation order
in 247 and 290. Repeated identical values still call SetVolume. Own pause skips
the fade call; ancestor-only pause does not freeze the child's fade.
The negative-elapsed state-2 branch applies value 2 without writing current.

**Observed.** PAN uses only the object's own field, including for a group
with a source. It does not propagate to descendants. Values outside 0..512
use 256 for the request. For `p <= 256`, convert p with the volume formula;
for `p > 256`, convert `512-p` and negate the result. Thus 0/128/256/384/512
request -10000/-1204/0/1204/10000. Mono and stereo take the same helper.
Helpers are `0x40eee8`, `0x410bac`, `0x425354`, `0x419f74`, `0x41f0dc`.

**Observed.** FILE creates a stopped buffer. A fresh PLAY fills half the
ring, applies volume 0 (leaf mute or group child refresh), applies own PAN,
then calls `Play(0, 0, DSBPLAY_LOOPING=1)`. It does not call SetFrequency.
Resume fills the new buffer, applies target volume, PAN, PITCH frequency,
then Play. A natural end calls Stop/Release without a preceding mute.
Fade-out applies its final value before Stop/Release. An immediate removal
applies leaf mute or group child refresh before Stop/Release. Group removal
visits children before the group. SetVolume, SetPan and SetFrequency are
not deduplicated, and their HRESULTs are ignored. Invalid frequency requests
are sent unchanged; the device can retain its previous accepted frequency.

**Observed on a system library, not engine behavior.** Windows 11's system
`dsound.dll` accepted 100..200000 Hz inclusive on silent secondary buffers
with 44100 and 96000 Hz source formats. Requests 99, 200001 and 0x80000000
returned `0x80070057` and retained the accepted frequency. Request 0 returned
S_OK and restored the buffer's own source rate. The offline mixer adopts
this acceptance range. This observation does not establish every historical
DirectSound implementation's range.

**Observed on a system library, not engine behavior.** The same library's
CreateSoundBuffer accepted PCM with one or two channels, 8, 16, 24 or 32 bits
and 100..200000 Hz. Three to eight channels, 99 Hz and 200001 Hz returned
`0x80070057`. **Observed.** FILE loads the metadata first. When the buffer
then fails, the helpers of 247, 290, 481 and 500 return a negative code, which
ends the worker. 555 continues: the object keeps the new metadata and its
source in state 0, so a later FILE or PLAY does nothing until SOUNDEND. The VM
applies the measured range in every mode, also without `--sound`.

**Observed.** Half-ring writes call
`Lock(offset, half_bytes, &p1, &n1, &p2, &n2, 0)`, copy both returned parts,
then Unlock. Stop and Unlock results are ignored. Position calls for TIME,
pause and refill request both play and write cursors. TIME and pause use
play; refill uses write. Modern DATA queries request play with a NULL write
pointer and lock one frame. Lock/Play/GetCurrentPosition treat any nonzero
HRESULT as failure, without a DSERR_BUFFERLOST branch or Restore call in
these paths. Legacy worker failures can request termination; Drapri 555
acknowledges queued helper failures and continues after natural/refill failures.

**Observed (Neko-nin disc and Steam).** A negative queued result branches
at `0x419e5b` to `0x419ea3` and returns the failure unchanged. The head is
not acknowledged or consumed, and later operations are not run. The worker
at `0x418a43..0x418c39` takes its error/exit path. A synchronous caller
polling only ACK can remain waiting; the negative value is not a normal
SOUND result. FILE, PLAY and PAUSE can propagate such helper failures.

**Observed in a bounded process probe (Steam 555).** With Play forced to
return `E_FAIL`, the sound worker exits with its current queue item still
unacknowledged: head 2, tail 3 and ACK 0 at the injected return and at the
thread exit event. The critical-section record at `0x834740` still contains the
exiting thread ID and recursion count 1. The worker's diagnostic MessageBox
call at `0x418c27` was replaced with an immediate IDOK return. No diagnostic
window was created. Each injected Play call follows a successful
SetVolume(-10000) and bypasses the original Play method. A muted Drapri
control with the same forced Play error completes three outer-loop
iterations instead.

This probe covers one queued Play failure, with the intercepted buffers muted
before Play. It does not execute the diagnostic UI or establish the disc
build's runtime behavior, other failure branches, hook timing invariance,
or complete original-game picture/audio equivalence.

**Open; host boundary.** The PLAY-retry feature does not select all of
these failure policies. Failed source/buffer creation, recursive pause/resume,
natural-end and refill behavior in the Neko-nin worker remain separate work.
The live host reports faults to its caller; it does not reproduce the native
unacknowledged wait or retain a critical section owned by an exited thread.

**Derived from the public API.** SetVolume uses hundredths of a decibel,
and pan attenuates one channel while the other remains at full volume.
For a volume request d, amplitude follows `10^(d/2000)`; the engine's 4000
coefficient therefore gives approximately squared VOLUME scaling.
[SetVolume](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/ee418150(v=vs.85)),
[SetPan](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/ee418148(v=vs.85)),
[SetFrequency](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/mt708937(v=vs.85)).

**Inferred: offline output policy.** `render --sound <file.wav>` writes
44100 Hz stereo16 because none of the five inspected versions specifies a
primary format. The software mixer retains the last accepted buffer controls
and adds voices in float, with the gains, ramps and filters measured below.
Only the WAV file clips to signed16. Mono duplicates into left/right before pan.
Of 24-bit and 32-bit samples the high 16 bits are mixed. The host accepts at
most 4096 buffers and 64 MiB of rings, and reports an error beyond that.

**Observed: the system's mixer.** The inspected versions leave mixing to
DirectSound. Its output was read back on Windows 11 in a test process of its
own, with a 48000 Hz float endpoint and blocks of 10 ms:

- Voices are added in float and nothing clips. Three voices of 30000 gave
  2.7466 of full scale. The endpoint's limiter takes the excess.
- Per side, d is the volume plus that side's pan attenuation. Above -10000
  and below 0 the gain is `floor(65536 × 10^(-n/200)) / 65535` with
  `n = max(1, floor((|d| - 5) / 10))`; 0 is unity. From -9645 on it is zero.
- A changed gain is reached in a straight line over 192 frames (4 ms), from
  the gain last mixed, also across Stop and Play. A buffer that was never
  mixed takes its gain at once.
- Play and Stop do not fade. Volume -10000 and Stop in one block cut as hard.
- Equal rates are passed through. Others go through a sinc with cutoff
  0.96634, under a Kaiser window of beta 9.998 and 31.042 source frames to
  each side, with no delay. Before the first frame it sees silence. Its
  history survives Stop and Play.
- After SetFrequency on a playing buffer, even to the same value, or to
  another rate before Play, a buffer is interpolated over four frames with
  Lagrange's cubic instead.

**Inferred: mixer policy.** Controls take effect at the worker's tick instead
of the next 10 ms block. A source above the output rate gets the same filter
with the cutoff and width scaled by the ratio; DirectSound was not measured
there. The filter looks up to 32 frames ahead and reads those again on Play.
A sound passed through keeps the part of a frame it started with out of its
position, also after its frequency changes. The cursors are not touched.

**Inferred: output contract.** Core owns the command queue, fades, logical
TIME, loop bookkeeping and the source intervals already copied into each half.
The output host owns PCM ring bytes and exclusively advances their physical
cursors. Core observes those cursors for TIME differences, refill and DATA;
it does not integrate a second physical position. Ordered `SoundOutput`
events expose the actual control requests and half writes for a trace host.
The existing logical `SoundPosition` override remains available to other hosts.

Source spans are decoded before Lock. `sound_output_read` separates codec
failure (false) from asset I/O errors. On 555, a failed first prefill retains
state 1, or state 0 with an occupied source after reload. It does not issue
Volume/Pan/Play. A failed resume keeps the prior PLAY state and pause tick,
with own PAUSE already clear; it ends the recursive resume visit. Refill
failure ends its sibling list while a caller can continue at its own siblings.
Older workers report the decoding fault. Failed fills retain the previous
physical ring contents and source map.

Object removal also sends `sound_output_dispose`, a separate host lifetime
notification. This reclaims software rings even after a failed 555 state-zero
reload. Native SOUNDEND skips Stop/Release in that state (`0x41f4f0..0x41f505`);
the unlink/free path (`0x44eb5d..0x44ebc4`) has no additional buffer release.
The lifetime notification adds no native method calls to the trace.

**Observed / Open (555 `0x41e14d..0x41e176`).** A negative decoder read frees
the temporary scratch allocation without releasing the source or buffer.
The worker ignores a refill failure, retaining its newly selected phase and
offset. The next scratch access and exact partial-packet/carry residuals are
not defined by the safe virtual model. The host keeps its virtual prefetch
counters, retains the last successfully written ring and reports subsequent
codec failures safely. These are explicit host boundaries.

The audio virtual clock can move during busy polling while script time is
unchanged. Such intervals advance the software cursor without appending WAV
frames. Other intervals map script time to audio time. A control takes effect
at the first output frame that is not before it: every frame before a tick is
mixed from the bytes and controls that precede the tick. The export contains
`ceil(render_virtual_ms * 44100 / 1000)` frames, with no device access.
The headless write cursor equals play as an explicit replay policy; a real
DirectSound write lead has not been measured. Without `--sound`, no PCM rings,
mixing work or output event streams are created and the original virtual
cursor and long-wait fast-forward remain in use.

**Inferred: streaming host policy.** The single-stream `AudioDecoder` keeps
encoded bytes, codec setup, a previous MDCT block and the current output block.
PCM storage is independent of duration. Seeking traverses packet headers from
the nearest packet that an earlier read or seek passed, from at most 1024 kept
marks, and synthesizes the adjacent blocks. WAV supports whole-frame reads from arbitrary
frame or millisecond positions. Vorbis millisecond seeks use seconds as f64,
as the native seek does. Valid streams match whole-file decoding sample for
sample. A page with a wrong CRC is skipped. Sequence and audio errors surface
when a read or seek reaches them; damaged-stream duration metadata is advisory. Loading checks
only the headers, as the native open does. Without `--sound`, nothing reads the
later packets except DATA, so their damage goes unreported. CLI DATA caches
sixteen such sources under a 128 MiB resident-byte budget, retaining one oversized
source when necessary. A sampled frame is shared between channel queries.

A seek to the advertised end discards buffered PCM without checking skipped
packets. It is a positioning operation, not a stream validation. A packet
that cannot be decoded ends the stream once every frame was read. The length of a file with missing pages runs from its first
granule to its last; a sequential read still reports the gap.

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
Whole-file decoding is capped at 134,217,728 interleaved samples across all
logical streams in one file; streaming has no length cap. Large codebook arrays share an input-derived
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

The page sync skips a page with a wrong CRC and searches on from inside it.
When it was the last page, the stream ends before it. Otherwise the file
opens, and the read that meets the gap returns -3, which the caller `0x41e17a`
treats as an error. The same holds for a missing page and for one of another
version. The length is the last page's granule less the origin of the first
one, so that it counts the frames of lost pages in between.
**Host policy.** A sequence gap fails whole-file decoding. Streaming keeps
these rules and reports the gap at each read or seek that meets it, where the
original's next read goes on. Inconsistent continuation flags and multiplexed
streams are errors, where the original drops the cut packet or returns -137.
Pages after the EOS page are ignored, where the original plays them, unless
they begin another stream. `TOTALTIME` counts the frames that can be read for valid streams.

## Text and voice metadata

**Observed.** The sampled TEXT tables contain no native voice-binding or
voice-wait argument. The inspected TEXT and WORD producers and their text
buffer reset helpers do not call the sound subsystem. Scripts issue
SOUND/SOUNDINFO to coordinate voice playback.
From 290 onward RETURNCODE stores NEXTVOICE from its second DWORD;
TASKINFO reads that stored signed value. It is independent of current
playback, not a search for a future SOUND command. 247 has no NEXTVOICE
operand. See [the text VM](vm.md).

## Live output and window lifetime

**Observed, static evidence.** These are five separate executable layouts;
500 is the selected `d5c7579a122a` build. Thread startup and loop entries are:

| Version | Startup | Wrapper / loop | Sleep requests | Priority request on this chain |
| ---: | --- | --- | --- | --- |
| 247 | `0x4300d7` | `0x40d604 / 0x40d650` | 20 ms | None found |
| 290 | `0x44684e` | `0x40d79c / 0x40d7ec` | 20 ms | Ideal processor, not priority |
| 481 | `0x461148` | `0x42259c / 0x4225e8` | Pending 3 ms, idle 20 ms | `SetThreadPriority(-1)` at `0x46116c` |
| 500 | `0x44f38a` | `0x41785c / 0x4178ac` | Pending 3 ms, idle 20 ms | None found |
| 555 | `0x464eb0` | `0x41c4a0 / 0x41c6e8` | Pending 3 ms, idle 20 ms | None found |

The CRT creates suspended threads and resumes them. Native done flags are
published before CRT thread exit; they are not OS joins. All five clear
reachable sound buffers before releasing the device. 555 releases its device
on the sound thread (`0x41c4fd -> 0x41e808`), before publishing done. The
other main shutdown paths wait for sound done, then release the device:
247 `0x405ee8 -> 0x4060b0`, 290 `0x407720 -> 0x408234`,
481 `0x41b780 -> 0x41cf48`, 500 `0x410d58 -> 0x4123c4`.

**Observed.** 247 has no BACKGROUNDEXEC operand or automatic focus pause in
its inspected sound loop. Later versions default `SYSTEM BACKGROUNDEXEC`
to 1. Its setter runs only while the main window is active. The sound worker
reads the main window's WM_ACTIVATE state, not WM_ACTIVATEAPP. The relevant
window, worker gate and recursive pause entries are:

| Version | WM_ACTIVATE | Worker gate | Recursive pause / resume |
| ---: | --- | --- | --- |
| 247 | `0x42c4e4` | No focus gate on inspected loop | Not present |
| 290 | `0x442b8c` | `0x40d80e` | `0x40d930` |
| 481 | `0x45c8cc` | `0x422620` | `0x422a78` |
| 500 | `0x449790` | `0x4178e4` | `0x417a74` |
| 555 | `0x45d2b4` | `0x41c754` | `0x41c8c8` |

The main loop also writes the forced byte every frame (481 `0x45bc60`, 500
`0x447c04`, 555 `0x45c5fc`). BACKGROUNDEXEC clears it, so a caption press
without a release ends there. Otherwise an inactive main window sets it and an
active one clears it; while it is set the script waits. The host's script waits
on the same condition. The main loop also clears the active byte of a minimized
window (`IsIconic`, 290 `0x406b7d`, 481 `0x41aa78`, 500 `0x410294`, 555
`0x410240`). The host relies on WM_ACTIVATE there; a window that is minimized
and still active has not been seen.

With BACKGROUNDEXEC=0, focus loss releases playing buffers and saves TIME.
It preserves each object's own PAUSE query. The queue still runs; global
pause freezes fades and skips natural-end/refill work. A normal resume
rebuilds buffers and restores gain, pan and pitch. Failures stop the recursive
visit; the worker has already cleared the latch and ignores that result.
Unlike an ordinary pre-555 PAUSE request's safe-host rebuild, a global resume
does not replace a buffer loaded during the pause. Later siblings can stay
paused after that failure. In 290, turning BACKGROUNDEXEC on skips the whole
focus gate, including resume of an existing global pause.

**Observed (481, 500, 555).** A separate global pause also gates the worker.
With background execution enabled it is latched. With background execution
disabled, a forced pause revisits the tree each iteration. New queued PLAY
requests are still allowed. A paused fade can set pauseTick on such a new
buffer before a later pause visit, which then skips that buffer. Freeze work
moves fade origin on each paused tick; resume does not compensate the final
interval again. The software runtime preserves these combinations.

**Observed.** WM_SIZE, maximize and ordinary caption movement have no direct
sound stop in the inspected main dispatchers. 555 PRODUCT 20011/20012 can
enable/disable caption pause. WM_NCLBUTTONDOWN on the caption then sets the
global pause; caption release/WM_EXITSIZEMOVE clears it. The corresponding
481/500 caption controls have no direct writer in the inspected executables.
The five dispatchers have no dedicated WM_POWERBROADCAST or
WM_WTSSESSION_CHANGE case. This does not establish Windows' device or
activation messages during lock, sleep, RDP or a device switch. Close behavior
depends on the script's window mode and confirmation result; shutdown follows
the normal exit request, rather than every close message directly stopping
sound.

**Observed.** DirectSoundCreate/GetCaps failure returns disabled in 247/290/500.
Cooperative-level failure attempts diagnostic `0x1adba`, then disables sound.
481 also has messages for five known creation HRESULTs; request 2 can fail
initialization. 555 initializes on its sound thread and acknowledges the
attempt to its main thread. It distinguishes request 1/2 diagnostics and
sets the sound-enabled byte to zero on failure. No inspected chain retries
the device. The versioned initialization entries above retain their precise
failure checks; this is not a claim about a modern driver running them.

CreateSoundBuffer failure is different: 247/290/481/500 report a worker error
and request exit without acknowledging the failed synchronous FILE. The
caller polls only ACK, so it can remain waiting; this is not a normal error
return to SOUND. 555 acknowledges the failed operation and retains its
versioned failed-load state. Neither path clears @4. These are static
consumer-chain results, not injected-error runtime measurements.

**Inferred: live host policy.** `play` owns a SoundRuntime, assets, per-buffer
decoders and AudioMixer on one independent sound thread. It uses the same
software buffer operations as export. A window thread sends evaluated,
validated requests and waits for synchronous results. No sound callback or
sound lock waits for the window. WM_ACTIVATE and caption state reach the worker
through atomics even during a native modal loop. Output initialization failure
leaves the picture running. On end, error or close the host cancels catch-up,
joins the sound thread, then destroys its windows. The 481 engine's sound
thread requests BELOW_NORMAL, the others request nothing, and all leave mixing
to the system. Here the sound thread mixes, so it and the device's thread join
the multimedia class "Pro Audio", or take the highest ordinary priority where
that fails. `--mute` does the same. Affinity is left to Windows.

The authority is monotonic system time, sampled independently of game-clock
caption/inactive compensation. Software ring cursors, worker-sampled TIME,
loop counts, fades and instantaneous DATA follow it. Device position only
reports consumption; it never changes those counters. The sink uses waveOut
at 44100 Hz stereo float, with no function or window callback. The device has a
thread of its own, since opening or closing a driver can take seconds; startup
waits at most three seconds for the first answer, exit two for the last.

Live output departs from DirectSound twice, because both can be heard:

- A sound stopped or released while audible continues for 8 ms under
  a half-cosine fade. DirectSound breaks it off at once, with a click. A title whose
  buttons sound on hover does this several times a second. Cursors, TIME and
  DATA stop at once as before. A sound paused and resumed at the same time is
  heard twice for those 8 ms.
- Whatever exceeds 0.95 of full scale, also a single sound, is turned down on
  both sides alike, 5 ms ahead of the peak and in straight lines. After it the
  distance to unity falls to 1/e every 200 ms; after a peak of 2.0 unity is back
  in under two seconds. DirectSound leaves what exceeds full scale to the
  endpoint's limiter. A mix that stays below comes out unchanged, 5 ms late,
  which adds to the 120 ms below.

`render --sound` does neither.

Each feed is at most 10 ms. Device and pending output together aim at 120 ms.
The system clock and the device's crystal differ, so the rate is corrected by
one part in 10000 per millisecond of averaged error, at most half a per cent,
with a 32-tap windowed sinc. At zero correction the samples are unchanged. A
device that runs dry gets its 120 ms back once, starting with silence. Over
240 ms the oldest frames are skipped back to 120 ms. Both joins fade for 3 ms.
A worker late by more than a second, as after sleep, mixes one second and goes
on from there; the rest of that time does not count for sounds.
Output latency therefore separates audible PCM from the current DATA cursor.
This queue and drift policy is not native DirectSound behavior.

The device is reopened after open, status, write, backward-position or
stalled-position failure: at once if it had played for a second, otherwise a
second later. A position stalls after 500 ms, or three seconds before its first
frame. Default endpoint identity is checked once a second. The WinMM position
is asked for in bytes and its raw counter is extended across the 32-bit wrap
before converting bytes, samples or milliseconds into frames. Up to 100 ms
backwards is noise. A driver changing the returned unit during playback
triggers a reopen, since the two counters cannot be compared. See [waveOutGetPosition](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-waveoutgetposition).
Reconnection retains the software mixer and every existing voice; it does not
reattach buffers. Before the first successful device initialization, @4 is zero
and the private voice is absent. First recovery initializes it at the current
clock. From then on @4 stays set, as the native initialization snapshot does:
SOUND keeps working through a later loss and is heard from the recovery on.
SOUND is still validated before its disabled early return. SOUNDEND and
SOUNDINFO remain active. Commands skipped before the first initialization are
not replayed. `--mute` opens the same device and sends only zeros.

Active decoders are keyed by buffer ID, with a 512 MiB retained-byte admission
budget, separate from the sixteen-entry DATA cache. Buffers of one file share
its encoded bytes, which count once. Over the budget other decoders are dropped
and rebuilt when their buffer reads again; codec setup has its own
input-derived bounds. A file is read on the sound thread when SOUND names it,
so a very large one on a slow disk can outlast the 120 ms.
Live catch-up mixes at most 20 ms per chunk and can be cancelled between chunks.
Device shutdown resets queued blocks, unprepares their headers, then closes.
A failed close retains its handle and storage for a later attempt. Up to four
such devices are set aside so that the next one can open. If final close fails,
bounded driver-owned storage is retained until process exit to avoid freeing
memory the driver may access.
No callback remains after that, and no thread except one whose driver has not
returned from its close for two seconds.

Public API references: [preferred endpoint query](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/drvm-mapper-preferred-get),
[waveOutReset](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-waveoutreset),
[waveOutClose](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-waveoutclose).

## Open

**Inferred: deterministic scheduling.** Headless playback uses a separate
virtual audio clock. Each wait of a synchronous command runs a complete
iteration at the current virtual time. A retained PLAY gets a second one at
the same time. The native worker sleeps between such passes, 20 ms in 247
and 290, so a fade started by one waited command can advance before the
next. The virtual clock does not move between them. The next timed pass
comes 20 ms after the last waited one. A command that waits for nothing
keeps the schedule, as in the original: its operations wait for the next
timed pass. SOUNDEND of an unknown ID returns at once and leaves the queue
untouched (247 `0x427a00..0x427a08`, 290 `0x4360f6..0x436117`, 481
`0x450dd1..0x450deb`, 500 `0x43e545..0x43e55f`, 555
`0x44ea30..0x44ea49`). The VM checks for the ID before consuming the queue.
FILE on an object in state zero queues no clear (555 `0x44db7c`) and returns when its
file is missing (555 `0x44dc4a`).
Before FILE, and before SOUNDEND removes an existing object, the virtual
worker consumes the queue without the rest of an iteration, so no queued
operation refers to a freed object. This does not move the next timed pass.
It is a host policy. It differs from the
original only for FILE on an unloaded object whose file is missing, which
queues nothing and leaves earlier operations for the next pass, and for
SOUNDEND of unloaded objects, which frees them with operations still queued.
The VM does not queue the clear that SOUNDEND leaves for such an object.
The original consumes it at the next pass, which keeps its usual time, so
the schedule is the same.
The clock
takes positive virtual game-clock deltas and adds
one millisecond per 1024 instructions without a yield while sound work is
pending, and more after each 500 of those, so that a loop without WAIT sees
the end of a long sound before the instruction budget ends. It does not advance `@1` or the rendering clock. The virtual
worker consumes queued operations at its timed passes and at synchronous
command barriers. A timed pass comes 20 ms after the last one. While nothing
plays and nothing is queued, it comes 20 ms after the latest clock advance
instead. From 481 onward the native worker sleeps only 3 ms after a pass that
leaves the queue non-empty. The VM retries a retained PLAY within its pass, so
that interval does not occur here. Live operation uses host system time.
Native OS scheduling and the first DirectSound cursor value are not
deterministic. These virtual update points are a replay policy. A wait of
ten seconds or more runs each sound by itself and skips whole periods of its
state, with the same result as running every update. Beyond 46 hours without
such a period, only the time and the loop count stay exact. The existing
instruction budget still applies to a busy loop without dialogue or choices;
sound progress and the reserved ROOT leaf do not reset that limit.

**Inferred: virtual Vorbis read sizes.** The virtual streaming buffer stores
source-byte intervals and silent padding, rather than a second PCM copy.
WAV copies follow the native byte extents. Virtual Vorbis prefill returns
up to the requested 4096 decoded bytes per read. The original `ov_read`
can return less at a decoded packet boundary. Its exact overshoot/carry and
the first loop-boundary latch can therefore differ from the virtual worker
when END or RESTART changes during prefetch. No original-runtime
packet-read sequence has been measured.

**Observed.** When `../` removes everything and nothing follows, the first
byte of the path stays in the buffer, so the name is that one byte.

**Observed (481, 500, 555).** The argument decoder clears its field map, so
a missing ID selects the unused string slot 0, a null pointer. SOUND (when
sound is enabled), SOUNDEND and SOUNDINFO pass it to the name normalizer,
which reads its first byte and crashes the engine (Erewhon `0x414424`,
euphoria 1.02 `0x407fa8`, Drapri `0x457024`). The VM skips the command
after argument validation. SOUND and SOUNDEND change nothing, and
SOUNDINFO leaves LET unchanged.

**Inferred: undefined native reads.** An empty modern ID joins the current
directory with `/` and then tests the byte before its heap argument buffer
for `/`. The name depends on heap contents, so the VM faults.
A one-byte component before `../` makes the original step in front of its
name buffer; the VM stops at the buffer's start.
FILE builds the buffer. The measured system library fills a new one with
silence, which is the byte 128 in 8-bit buffers, and the VM does so too: DATA
before PLAY is 0. DATA beyond the available
source returns -1. This does not establish the split lock or a stereo16
right read at the physical ring's last frame. Native division overflow also becomes
a VM fault. **Derived.** Scripts cannot reach the fade slope overflow, which
needs `(target - base) << 10` to be `i32::MIN`. VOLUME stores a low DWORD
of at most 256, and a fade stops at its target, so the difference stays
within ±256. A virtual loop that cannot produce any PCM frames also faults.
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
The headless virtual device reports enabled for a positive signed configuration
request byte. It opens no physical sound device.
The asset interface still probes replacement headers. A private WAV UID
ignores that WAV codec result; host I/O errors remain VM faults.
Sound paths may contain parent components that stay within the game root.
The host validates the complete CP932 input before removing components.
Absolute paths, root escapes, colons and NUL bytes remain errors.

**Open.** PCM quantization uses the worker's default nearest-even x87
rounding as a static derivation. The euphoria 1.02 process observation cited
in the [VM notes](vm.md#default-version-500-precision) found `0x027f` on
non-main threads. It did not sample the PCM conversion instruction itself,
and it does not establish that boundary in the other builds.

Non-ASCII resource-name comparison can depend on the native CRT locale. General INFO result writes to system string slots need
separate auditing; ordinary LET's restrictions do not prove their rules.
Native device-loss, RDP and power-transition timing remain unmeasured.
Offline mixing opens no audio device.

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
