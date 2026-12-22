# Text VM

Native addresses use the [build defaults](README.md#executables-behind-the-addresses).
Unmarked 500 addresses refer to euphoria disc. The precision subsection
identifies paired disc/update addresses separately.

## Design

The core runs decoded `Script` instructions against YSCM and YSLB. A program
counter identifies a script and instruction, and a call frame owns the return
address and control stacks. Instruction targets use the address conventions in
[YBN](ybn.md). The same interpreter can run game code and the game's E-ris
system scripts.

The core evaluates signed 64-bit integers, double-precision floats and
strings in their original Shift-JIS bytes. YSVR supplies initial values for
global, static and folder variables. For 481/555, ordinary variables use one runtime
slot per variable number. A declaration replaces that slot's type, dimensions
and contents. Calls, returns and task switches keep the replacement. Startup
applies global and folder rows in file order. A script's first cache load applies
its static rows; a cache hit keeps the current slots, including changes made by
other scripts. The older profiles retain the inferred model of folder visibility
and declarations in the current call frame. Their declaration lifecycle has not
been compared through the same native call chain. Array storage bounds-checks
each index and allocates cells as scripts write them.
Each call frame has typed slots for its incoming arguments and call results.
Scripts also write those slots: `es.S.NAME.GET` in the 555 titles adds to
`@PINT(1)` and then indexes with it. Reads and writes of the argument, result
and task registers resolve to the same frame slot. The presence flag is
read-only.

The host receives raw dialogue and handles presentation, input and read-only
asset access. The terminal host decodes dialogue for stdout and retains inline
speaker names. It writes choices to stderr and reads a 1-based selection from
stdin or `--choices`. The VM resumes through the game's button handler or
hit-test branch.

## Stage A evidence

**Observed (481).** The Japanese installation's PE (SHA-256 prefix
`a2e27ed71683`) contains `SYSTEM_START` at file offset `0x1d2acc`.
The executable code at `0x66894` loads its address. YSLB resolves
the label to `yst00148.ybn`, whose first instruction is `GO es.ERIS`.
`es.ERIS` begins with a debug-window guard and calls `es.S.GO` with
`PSTR="ES.FIRST"`. `SCENARIO_MAIN` in `yst00424.ybn` performs setup and
`GO` transfers to the opening label in `yst00181.ybn`.

**Derived (481).** Literal string targets resolve through YSLB. The branch
addresses point to decoded instructions. An `IF` with an absent alternative
and false integer condition takes its second branch target, at `IFEND`.
The entry guard's `Z` operator compares two integers with `>=`. YSVR
initializers give the observed global debug flag and the script-static
threshold. The reached `STR` and `LET` operands perform scalar assignment.
The opening `WORD` instructions have raw-text arguments. The host receives
those bytes in executed order.

**Derived.** `GOSUB` saves the caller's next address and creates a parameter frame.
`RETURN` restores that frame and publishes the result registers. Ordinary
variable slots remain shared in 481/555. An
operand-free `END` terminates execution.

**Observed (Drapri 555).** Controlled replay of the original readers, script
cache, compiled `GOSUB`, `INT`, `FLT`, `STR` and `RETURN` instructions retains
the inner declaration after both returns. The same descriptor holds its new
array shape and contents. Separate controls use synthetic decoded YSVR rows:
the last applied row wins, a later script can replace the type at the same
slot, and returning to an already cached script does not restore its old row.
`VARACT INIT` group flags select the original global YSVR rows by type and
class. Classes 1 through 4 use those masks. Other classes and rows without a
type reinitialize even when no mask is present. Untyped reads remain unsupported.
Reinitialization restores their metadata and initial values, even when
a runtime declaration changed the current type. Zero-valued flags still count
as present. Archive I/O and resolved command operands were supplied by the
controls where required. These controls do not establish full game recovery
or the lifecycle of every 555 executable.

**Derived (three fixed 481 builds).** The complete normal declaration, YSVR
startup/cache and call/return paths in Erewhon, Maggot baits and Fraternite
use the same global slot ownership. Their reset helpers also distinguish
visibility from class and apply the unclassified/untyped-row exception above.
These are separate static readings of each executable. No 481 process was
run for this lifecycle comparison.

## Entry and input

**Observed.** All nine samples declare `SYSTEM_START`. Erewhon, euphoria,
Maggot baits, Fraternite and SACRIFICE VILLAINS also have an
`es.S.GO("ES.FIRST")` call and a compiled `SCENARIO_MAIN`. Four-leaf,
the 290 sample and both external-text 555 samples lack that compiled
label. The external scripts can define their own scenario labels.

The VM runs the boot code, including `ES.FIRST` and the system tasks. The
terminal offers New game when a supported title loop is ready. The selection
runs the compiled title button handler. A script transition back to the
title can open the prompt again. For modern story choices the E-ris
scripts supply option strings in the `ES.SEL.SET` parameter registers.
The terminal dispatches the selected number to the compiled button handler
at a `WAIT`. The legacy selector reads the `SEL.CG` hit test and the
left-button state. It reads the current disable array assigned by `es.SEL.A`
when it opens the prompt. The 290 selector checks alpha with `ONMOUSE2`
and reads the left button at `@82`. Its graphical selector creates numbered
`SEL4.BTN.OFF` layers. The terminal lists the layers that exist and passes
the original button number back through the hit test.
The terminal stops when replay choices are exhausted or stdin
closes at a prompt.

**Derived.** Tasks keep separate call frames, incoming arguments and wait
positions. `TASK` starts or configures a task. An omitted ID selects the
current task. `E` and `A` govern whether it runs and `Z` gives its priority.
`TASKINFO` reports its availability and state. `TASKEND` removes it. `RESTART` requests another scheduler pass without
resetting the current script position. `nekonin.exe` sets the restart flag
at `0x450375` and checks it in the scheduler at `0x404231`.

**Observed (all five versions).** Before the first script runs, the engine puts
two nodes into the task list. The first is a task group with an empty name.
The second is `SYSTEM`. Both have Z=100. Ordinary tasks created without `Z`
start at 1 (555 `0x450475..0x450489`). Restoring `SCRIPTPOS` keeps the existing
task's Z.

| Version | Sample | Group | `SYSTEM` |
| --- | --- | --- | --- |
| 247 | Four-leaf | `0x4305df` | `0x43060e` |
| 290 | eroge | `0x44717d` | `0x44726f` |
| 481 | Erewhon | `0x46443c` | `0x464587` |
| 500 | euphoria 1.02 | `0x44fe65` | `0x44ff4e` |
| 555 | Drapri | `0x46855c` | `0x468588` |

Every engine applies `Z`, then the label, `E` and `A`, then `SCRIPTPOS` and
`RESTART`. An operand the command leaves out keeps the task's old value.
`Z` takes assignment operators. Every operator except addition raises a
result below 1 to 1. In 247, 290, 481 and 500, `RESTART` applies the operand
a second time. RESTART checks presence, including zero (247 `0x428665`, 290
`0x437311`, 500 `0x43f895`). In 555, a present `RESTART` uses `Z` as a
pass cutoff instead of assigning the task's priority. Both host modes use
this presence check. 247
and 290 reject a label for an existing task and append `NO` to the task
name. `TASKEND` and a `TASK` without a label need an existing task. `TASKINFO`
about a missing one clears its destination. A `TASK` that pauses the last
runnable task stops the program.

**Observed (Drapri 555; separately derived for Erewhon 481).** Normal input passes use the same traversal
from startup. Disabled or inactive tasks are skipped before their FRAME
count is decremented, so a frame wait pauses while the task is disabled.
An earlier `RESTART` does not select a different rule. The inspected 555
entry calls the walker at `0x404253..0x404258`; its E/A checks are at
`0x40451f..0x40452c`, before FRAME at `0x40456f..0x404577`. The 481 entry
calls its walker at `0x40414d..0x404152`; its E/A gate also precedes FRAME.

The inspected 481/555 loops have no fixed limit on restart passes within one
input tick. At `0x404237..0x404284`, a pending request clears the request
flags, increments the pass generation and visits the task list again.
The corresponding 481 loop is `0x404135..0x40417a`.
It does not return to the message pump. Error and user-abort paths can
still stop execution. The VM's `IDLE_LIMIT` is its own instruction guard,
not an observed native restart-pass budget.

**Observed (all five versions).** The walk is at `0x40267c` in Four-leaf,
`0x404004` in eroge, `0x404380` in Erewhon, `0x4040a8` in euphoria 1.02 and
`0x40449c` in Drapri. For each task it does these steps in order:

1. Check `E` and `A`.
2. Step the task's text. The visit ends here while the text is not complete.
3. Count FRAME down.
4. Check TIME, then run the task.

The list is sorted by Z. 247 and 290 put a new task below its equals. 481, 500
and 555 put it above them. Setting `Z` in 481, 500 and 555 always moves the task
above its equals, even when the value stays the same.

A pass reads the list length once and counts places from the top. So the place
of a task can change under the pass:

- A task created above the running one waits for the next pass.
- A task created below it takes a place that the pass still visits. The task
  at the bottom can move past the last place, and then it waits.
- 247, 290, 481 and 500 mark visited tasks and do not run one twice in a pass.
  555 has no such mark.

The empty group never runs, but it counts as a place. In 481, 500 and 555 it is
below `SYSTEM`. A lower task that `SYSTEM` creates at startup therefore runs in
the same pass. In 247 and 290 the group is above `SYSTEM`, so that task waits.
In 555 the group also uses up a `RESTART` cutoff of 100 or more.

Text is stepped before FRAME, so the pass after a RESTART can end a text wait in
the same tick. The story scripts of Maggot baits depend on this: the story
writes its next line before the text task goes on. The eroge load script
depends on the place rule. It creates the story task, waits two frames and
restores `SCRIPTPOS` before that task reaches its start label.

The VM follows these rules in live runs of every version. A recorded Drapri
run reaches each `WAIT` in the same frame as the original.

A successful typed group LOAD ends only the current task's command chain
in that pass. It advances no frame clock. A pending RESTART can resume its
next instruction in another pass during the same live input tick. These
paths do not establish parity for every folder, text-wait or callback state.

`WAIT` advances a virtual clock and schedules the next runnable task.
At the same millisecond, both live and fast-forward execution visit higher
Z first. Fast-forward execution still chooses an earlier wake time before
considering Z.
Headless scenes are published once after the tasks at a virtual timestamp
finish. A pending click capture lets already-due scene tasks finish while
holding the clock and synthetic input. Title readiness compares completed
layer states, so a higher-Z input task cannot settle the picture before
its lower-Z animator runs.
For mode-zero text with a recognised script click path, a line capture records
the task that emits its target text. After that task queues `RETURNCODE`, it
stays available to task queries but stops producing more text. The scripted
consumer continues to the click wait before capture finishes the scene.
`SYSTEMINFO SCRIPTNUM` and `SCRIPTFILE` use the indexed source paths.
The E-ris scripts read a file index starting at 1.
[YU-RIS TASK](https://yu-ris.net/manual/yu-ris/html/control/task.html)

**Observed (static REA/Ghidra).** The inspected TASKINFO handlers are
Four-leaf 247 (`0x429004`), Eroge 290 (`0x43868c`), euphoria 500 (`0x440c70`),
Erewhon 481 (`0x453cb4`) and Drapri 555 (`0x451838`). `TASKINFO FILE`,
`FILENO` and `LINE` read the selected task's current script path, script
number and source line. Without `ID` that is the `TASKINFO` instruction itself. With `ID` it
is the instruction the task fetched last. 247 (`0x429221`) and 290
(`0x438ad9`) keep the last source line with the task, and `SCRIPTPOS`
restores it. The others look the line up from the position. Only the 481 and 555 command
tables have `FILE0`, `FILENO0` and `LINE0`. With no `GOSUB` on the task's
stack they read the same position. Otherwise they read the file and line of
the outermost `GOSUB` that has not returned. The engine saves those when it
pushes a call (Erewhon `0x445558–0x4455bb`, Drapri `0x442adc–0x442b3f`).
Drapri's `yst00182.ybn:0x70c–0x728` stores both forms as a scenario
position. **Inferred.** The VM also counts its own click-wait callbacks as
calls on that stack. REA records: Erewhon
`ev_6bfcbabe277d85d221e611a5792bcee7f05f5ba6d9f1ec2a40d357196b78e8f9` and
`ev_6b20c9b4959a185f5dcc391c96d010d2b9e58609bf996c34bb7914a6a219de18`, Drapri
`ev_39cb64dda86fb71b2ceeb5837074a0f82df87a0fcbc3feeae72284f2b940c081` and
`ev_a1ccb4557c79c6a44789b5f093adcc01b073465c320a1800ab353388ae6fce66`.

**Observed and derived (247, 290, 481, 500, 555).** `TASKINFO SCRIPTPOS`
saves the next instruction and the IF, GOSUB and LOOP stacks. The signature
is the eight raw bytes `01 02 03 04 05 06 07 08`. Numeric fields use
high-nibble-first characters `a` through `p`. LOOP counters save their low
32 bits and restore them with sign extension. Call script numbers truncate
to 16 bits. The 247 and 290 arrays hold 16 records; the later arrays hold 64.
IF records retain the LOOP depth at entry. LOOP records retain the IF depth.
Call records retain both depths, so restoration must split the global stacks
at the saved call boundaries.

The 247 envelope saves source line, inline byte cursor and script number.
The 290 envelope saves source line, inline byte cursor and raw source path.
The 500 envelope saves TEXTLINE, split instruction index and source path.
These three envelopes also save two layout-specific state bytes. The 481
and 555 envelopes save TEXTLINE, instruction index and source path without
those bytes. Path readers clamp their byte count to 262 and compare ASCII
case-insensitively. `TASK SCRIPTPOS` restores position fields without clearing
existing locals or parameter registers. NEXTVOICE is not serialized.
Malformed encodings and invalid addresses return a VM fault.

`RETURNCODE` supplies TEXTLINE from its descriptor's first DWORD.
From 290 onward the second DWORD supplies NEXTVOICE. These are signed
32-bit query results, not a scan for a later voice command. `SYSTEMINFO
TEXTNUM` reads the selected YSTL record's compiled text count. NO is a
one-based table position; absent or out-of-range NO returns zero.

**Inferred.** The terminal advances one frame wait by 250 virtual
milliseconds. This speeds up animation timers in a text session. The VM
queues a press at the loop wait in a recognised legacy click routine. The
button count is 1 on the press tick, then counts released ticks from -1.
Script writes stay visible within the tick. The press is global input, like
a real click: it lands at the wake tick even if the waiting routine has
already returned. An E-ris click wait can also dispatch the compiled click
callback. The 555 text path requests that callback after `es.TX.CLICK.PRE`
returns. Animations advance through the game's timer and sprite tasks. The
graphics host tracks layer IDs, dimensions and enable state.
Layers without explicit dimensions use the configured window size.

**Observed (cut-in).** `ES.CSEL.SET` stores `PINT` as the mode and `PINT2`
as a time limit in milliseconds, with -1 for none. Mode 2 counts direction
changes of the mouse, wheel or keys. At 61 it calls `ES.CSEL.BTN.SEL.ON`
with `PINT=1`. A set time limit that expires calls it with `PINT=0`
(SACRIFICE VILLAINS `yst00036.ybn`, lines 990–1064). All six calls in the
samples pass `PINT2=-1`. **Inferred.** The terminal completes both modes by
calling `ES.CSEL.BTN.SEL.ON` with `PINT=1`, as a player who finishes the
gesture would. It never takes the timeout path.

**Observed (247).** `Four-leaf.exe` appends `WORD` bytes at `0x42bb8d`
and records a flag per character at `0x42bbf4`. `$57` reads the bytes,
and `$58` reads the flags through `0x410821` and `0x41080b`.
`RETURNCODE` adds the end flag at `0x4262bf` and yields. The engine clears
the buffers before resuming the producer at `0x402b7c`. Four-leaf's text
task reads those flags to enter the path that drains its sprite queue.

**Observed and derived (247, 290).** The producer yields after RETURNCODE.
In script-output mode the text task reads the stream before it resumes.
In built-in mode the native text consumer advances the stream and waits
for its controls. Automatic controls precede E in C, R, P order. Explicit
controls retain their native command order. The 247 CLEAR helper only
clears an armed stream; the later handler arms it before clearing. `_`
also writes the legacy stream. Script writes to the read-only text slots
do not replace that stream.

### Local calendar

**Derived, pinned builds.** The `@0` getter calls `GetLocalTime` in all five
versions (Four-leaf `0x410cdc`, eroge `0x411f1c`, Erewhon `0x44b097`, euphoria
1.02 `0x41b36c`, disc build `0x41b270`, Drapri `0x448a03`). Its 16-entry table
(Drapri `0x578160`) selects current local time in row 0 and the startup
snapshot in row 1. Columns 0..7 are year, month, day,
weekday (Sunday is zero), hour, minute, second and millisecond. Drapri's
startup stores `SYSTEMTIME` at `0x8722f0` through the call at `0x46794e`.

Windows hosts supply this clock through a safe core interface. Each
current-time field read samples the local clock; startup fields remain
fixed across load operations. The getter leaves the declared `@0` shadow
storage intact. Hosts without a calendar source retain the existing shadow
reads. Recorded calendar replay remains unverified.

### Desktop input and timing

**Observed (247, 290, 481, 500, 555).** `YSCM` stores 37 terminated strings
before a 256-byte mapping from fixed key aliases to virtual-key counters.
Erewhon copies it at `0x45ef00–0x45ef36` and reads it at `0x44a76b`.
Presses count `1, 2, …` and releases count `-1, -2, …`. The indexed
getter uses the virtual-key code. The last fixed slot reads the aggregate
keyboard state. That aggregate, virtual-key slot 0, ORs a fixed set of
117 codes in the executable rather than the YSCM mapping. Four-leaf keeps
it as a 256-byte mask (`0x475100`), later builds as a 117-byte list
(Eroge `0x4a5060`, euphoria `0x55e000`, Erewhon `0x5909a0`, Drapri
`0x5797c0`). The set also counts Pause, Print Screen, the
separator key and the left and right modifier codes. No sample YSCM lists
them, and the 247 and 290 mappings also omit End and Home.
In Four-leaf, `INPUT KEY=0` and `INPUT MOUSE=0` skip the keyboard and
mouse updates, so those counters keep their values (`0x405704`,
`0x405680`). Eroge gates its keyboard update the same way (`0x4069d4`).
The VM instead counts the device's keys as released. No sample turns
either device off.
The latest keyboard and mouse press are separate latches.
The script can clear them or write a counter. Erewhon checks the sign of
a write against the current physical state at `0x447038`.

| YSTB | Main X/Y slots | Indexed key slot | Fixed key slots | Key-code constants | Display width/height | Close request |
|---|---|---:|---|---|---|---:|
| 247 | 68 / 72 | 77 | 80–206 | 408–533 | 53 / 54 | 56 |
| 290 | 70 / 74 | 79 | 82–208 | 346–471 | 55 / 56 | 58 |
| 500 | 81, 82 / 86, 87 | 92 | 95–223 | 363–490 | 63 / 64 | 67 |
| 481, 555 | 133, 134 / 138, 139 | 144 | 147–275 | 415–542 | 115 / 116 | 119 |

**Observed (247, 290, 481, 500, 555).** The key-code slots read a byte
from the same YSCM mapping as the fixed key slots. Their handlers are
`0x41094b`, `0x411b76`, `0x44a619`, `0x41adf6` and `0x447f85`.
In Erewhon, the E-ris click handler reads mouse and Enter codes from
`@415` and `@512`, then reads the live counts through `@144[code]`.
The script pauses its scenario on the intro text control and resumes
it through that click handler (`yst00181.ybn:0x14c–0x150`,
`yst00042.ybn:0x2f0–0x324`, `yst00006.ybn:0xa8`).

**Observed (481 and 555).** `WAIT` takes a nonzero `FRAME` first and
uses `TIME` only when `FRAME` is absent or zero. A bare `WAIT` does
not yield. The 481 operand decoder at `0x4297d5` clears the presence
table before marking supplied operands at `0x42987c`. Erewhon
`0x458332–0x45839f` and Drapri `0x455d58–0x455dda` continue
immediately when both operands are absent or zero. The native
scheduler samples
input before running a script round. It carries the fractional part of
the 16.16 frame interval. The installed samples target 60 rounds per
second. `@1[0]` reads the system tick count. `@1[1]` uses the game clock.

**Observed and derived (481).** Native caption movement records a u32
`timeGetTime` interval at `0x45bd10` and `0x45bcac` while the byte at
`0x8092f4` is set. No instruction sets it, and selected 500 (`0x7d236c`) never does
either. 555 keeps it at `0x8721f4`: `PRODUCT COM=20011` sets it (`0x459ace`)
and `COM=20012` clears it (`0x459ac2`). Drapri and Neko-nin do so around
their credits. While it is set, the host subtracts the interval from
`@1[1]`. Elapsed time and system uptime keep advancing.
The nine complete script sets use only `@1[0]` and `@1[1]` and contain no
TIMECOUNT assignments.

**Observed (247, 290, 500, 481 and 555).** All indexed timer results are
zero-extended unsigned 32-bit values. `@1[0]` is the system tick count.
247 and 290 support only `@1[1]`; indices 2 through 4 return zero. Their
first timer subtracts a startup tick without inactive-window compensation.
The later engines have four timers, initially running with the same
startup tick. In 481 and 555, scalar `@111` aliases `@1[1]`. The scalar
dispatch tables are Erewhon `0x58eaa0` and Drapri `0x5778c0`; entry 111
reaches the same first-timer state in each build. `SYSTEM TIMECOUNT`, `TIMECOUNT2`, `TIMECOUNT3` and `TIMECOUNT4`
control them in that order. Each supplied value is narrowed to a byte:
0 pauses, 1 resumes, and other byte values are ignored. Repeating the
current value does nothing. All operands are read before any switch changes.

A stopped timer reads its saved tick minus its base. Resuming any timer
adds its stopped interval to the **first** timer's base, even for timers
2 through 4. It then clears that timer's saved tick. This native behavior
can wrap the first timer while a different timer catches up. Inactive
intervals and enabled caption compensation instead adjust each running
timer's own base. A stopped timer receives neither adjustment. All tick
subtractions and base additions wrap at 32 bits. These script counters
are separate from the VM's scheduling clock, so stopping one does not stop
`WAIT` or animation work.

| Version and pinned build | Indexed reader | SYSTEM timer chain | Startup base stores |
| --- | --- | --- | --- |
| 247 Four-leaf | `0x410ca4` | No timer fields (`0x429be8`) | `0x430236` |
| 290 eroge | `0x411ee0` | No timer fields (`0x436e9c`) | `0x4468c1` |
| 500 euphoria disc | `0x41b352`, `0x41b24d`, `0x41b202`, `0x41b225` | `0x43efe7` | `0x44f3ed–0x44f3fc` |
| 481 Erewhon | `0x44b223`, `0x44b071`, `0x44b01e`, `0x44b04a` | `0x451bfc` | `0x463b16–0x463b25` |
| 555 Drapri | `0x448b8f`, `0x4489dd`, `0x44898a`, `0x4489b6` | `0x44fa7f` | `0x467c50–0x467c5f` |

The same switch, compensation and wrap behavior was checked separately in
euphoria 1.02 and the older and newer 555 builds: Neko-nin disc, Neko-nin
Steam, Drapri and SACRIFICE VILLAINS. The address table uses the disc build
for 500 and Drapri for 555. The executable identities are listed in
[the format index](README.md#executables-behind-the-addresses).
The fixed-clock function checks replace `timeGetTime` with supplied ticks;
they do not establish live frame timing. Live reads use the host's sampled
clock. Save/load restoration of the counters remains unverified.

**Derived (481 and 555).** The desktop maintains separate round and
monotonic-millisecond deadlines. Each round samples input once and
resumes the ready tasks in priority order. Keyboard, mouse and close
state reach the title, option and dialogue callbacks through their
script variables. `WAIT TIME` uses the wall-clock deadline even
if script execution pauses while inactive. The game clock in `@1[1]`
excludes that pause. The headless replay scheduler retains its virtual
one-frame default for a bare `WAIT`.

### Recognised E-ris labels

The terminal finds its input hooks by label name. A name matches exactly,
or without ASCII case when only one label matches that way. A bundle
without a hook runs without that input. The watchdog error names the
missing title, story choice and click wait groups.

| Hook | Labels and layers |
| --- | --- |
| Title menu | `ES.TITLE.LOOP` with `ES.TITLE.BTN.START.ON`, or `es.SceneTitle` with `es.SceneTitle.Start` (and `es.SceneTitle.DOWN` when it tests a button); `ES.TITLE.INIT` or `SCENARIO_TITLE` reopens it |
| Story choice (modern) | `ES.SEL.SET` with `ES.SEL.BTN.SEL.ON` |
| Story choice (legacy text) | `ES.SEL.SET` without a modern menu, layer `SEL.CG`, disable flags assigned in `es.SEL.A` |
| Story choice (legacy graphical) | `es.SEL4.SET`, layers `SEL4.BTN.OFF` 1 to 11 |
| Click waits | `es.TX.CLICK`, `es.ScriptWait`, `es.CLICKWAIT`, `es.MoviePlay` |
| Dialogue and text clicks | `es.WA.SET` and `es.TX.CLICK.PRE`, with `ES.GAMEMAIN.TIP.CLICK.LEAVE.ONCE` or `ES.GAMEMAIN.TIP.CLICK.ON` |
| Cut-in | `ES.CSEL.SET` and `ES.CSEL.BTN.SEL.ON` |
| Narration (555) | `es.ScenarioAddText` |

A routine's wait is its last `WAIT` followed by `LOOPEND` before its
`RETURN`. `es.SEL.A` must assign its flags as `@array[loop counter]`. When
it exists in another form, the legacy text menu stops with an error instead
of enabling every option. The graphical range 1 to 11 is the count of the
loop in Eroge's own selector (`yst00127.ybn:0xe48`), not an engine limit.

The VM stops at an operand-free `END`, a requested `--max-lines` limit or an
unresolved choice. The CLI reports the reason on stderr. It fails as stuck
after 60 million instructions without dialogue or a choice
(`--idle-limit`). The count restarts at each dialogue record and answered choice. The
longest stretch measured for the Stage B openings was 24.8 million instructions,
from Erewhon's boot to its first line. When a
bundle lacks the title, story choice or click wait labels the terminal
recognises, the error names them. It bounds call and control
nesting at 64, the task queue at 256 and the unpacked script bundle at 64 MiB.
Expression stack growth is bounded by the argument's framed tokens. Unsupported
operations include the script and byte offset. The run summary counts
executed instructions, distinct commands, dialogue, choices and host stubs.

The opt-in suite checks script archive listings, extraction digests and
disassembly counts. It replays a fixed opening for each title and checks
longer replays through the four Stage C stop points. The original
Erewhon `WORD` records agree byte for byte with MeguLit before terminal
decoding. euphoria has 216 `WORD` records in `userdefine` scene definitions.
The terminal excludes those definition records from the dialogue transcript.
[Erewhon sample notes](../games/erewhon.md)

## Expression evaluation

**Derived (247, 290, 481, 500, 555).** The evaluator consumes the framed
postfix stream from the YBN decoder. Numeric and string literals, unary
negation and conversions, arithmetic, comparisons, logical operators and
bitwise operators use the documented expression operators. String addition
concatenates bytes. An index marker collects the preceding index values
in source order. [YU-RIS basic syntax](https://yu-ris.net/manual/yu-ris/html/basic/basic.html)

**Observed (247, 481, 500, 555).** `IF` truncates a floating result toward
zero. Float operands of `&&` and `||` are compared with zero at their
original precision. Integer division and remainder by zero write 0 to the
expression result. Euphoria's zero paths are at `0x41c4ba` and `0x41c56e`.

**Observed (all six pinned builds of the five versions).** Compound
assignment calls a handler chosen by the destination's type, not the
expression operator. Unlike the expression operators, the integer and
floating `/=` and `%=` handlers keep the destination for a zero divisor.
The floating test also keeps it for NaN.
Floating `/=` divides at the main thread's precision.
Floating `%=` truncates both operands with FISTP,
takes the signed integer remainder and stores it as a double. Thus
`7.75 %= 2` gives 1.0 and `-7.75 %= 2` gives -1.0. NaN and values outside
`i64` convert to `i64::MIN`. The zero test precedes FISTP. A nonzero
divisor between -1 and 1 converts to 0
and reaches the CRT's integer divide exception, which crashes the engine.
The VM keeps the destination for that divisor too, as for zero. The
handlers below, run in an emulator on 304 floating and 48 integer operand
pairs, gave the same result in every build under the same control word.

| YSTB | Integer `/=` | Integer `%=` | Floating `/=` | Floating `%=` |
| --- | --- | --- | --- | --- |
| 247 | `0x4122fc` | `0x412364` | `0x4125dc` | `0x412638` |
| 290 | `0x41369c` | `0x413708` | `0x413998` | `0x4139f8` |
| 481 | `0x4291b0` | `0x42921c` | `0x4294ac` | `0x42950c` |
| 500 (1.02) | `0x41ca14` | `0x41ca80` | `0x41cd10` | `0x41cd70` |
| 500 (disc) | `0x41c918` | `0x41c984` | `0x41cc14` | `0x41cc74` |
| 555 (Drapri) | `0x4231f4` | `0x423260` | `0x4234f0` | `0x423550` |

The VM applies the integer rule when both operands are integers. An
integer destination receives a floating value through FISTP; see
[Evaluation stacks](#evaluation-stacks).

**Derived (all six builds, static reading).** The floating `&=`, `|=` and
`^=` handlers also truncate the destination and the value with FISTP. They
apply the 64-bit operation and store the result as a double, so
`7.75 &= 2.9` gives 2.0. The `&=` handlers start at `0x4126f8` (247),
`0x413ab4` (290), `0x4295c8` (481), `0x41ce2c` (500 1.02), `0x41cd30`
(500 disc) and `0x42360c` (555). `|=` and `^=` follow at 0xA4-byte steps.
They were not run in the emulator. The integer `&=`, `|=` and `^=`
handlers remain unverified.

**Observed (481, 555).** The integer parameter register, system variable
53, bypasses these handlers. Its inline `/=` and `%=` call the CRT's
`__alldiv` and `__allrem` with no zero test, so a zero divisor crashes the
engine: Erewhon `0x446b82` → `0x446c9e` / `0x446cde`, Drapri `0x444124` →
`0x444240` / `0x444280`. The VM substitutes the variable handlers' result
and keeps the register. 247, 290 and 500 have no such path.

**Inferred (247, 290, 481, 555).** Integer arithmetic wraps at 64 bits.
Converting a string to a number reads a decimal value
and yields zero for an unparseable string. The 555 backlog scripts assign an
empty string to an integer array element when clearing it.

**Derived.** Bytecode literals double a Shift-JIS backslash. The VM
unescapes those pairs at character boundaries. `VARACT COPY` and `CUT`
use one-based character offsets. `DIMSIZE`, `PUSH` and `POP` use the
declared array and its sparse cells. An assignment to the whole array
fills every element. `VARINFO` reads ranks, sizes, character properties
and search results. In the 555 text scripts, `STRTYPE % 10` distinguishes
single-byte and double-byte characters as 1 and 2. A 555 folder declaration
is visible in its subtree.
[YU-RIS VARACT](https://yu-ris.net/manual/yu-ris/html/variable/varact.html)

**Inferred.** Before a conditional scalar declaration runs, reads yield
the type's zero or empty value. Supported `MATH` variants use a host math
backend. The x86 host uses x87; the portable fallback uses the 500 precision
rules below.
[YU-RIS MATH](https://yu-ris.net/manual/yu-ris/html/math/math.html)
Observed signed-zero rules and remaining numerical differences are listed
in [MATH numerical behavior](math.md).

**Observed and derived (all nine executables).** `MATH RND` uses MT19937
with 624 words, a 397-word twist and the `1812433253` seed recurrence.
Startup passes the low 32 bits of `timeGetTime`. Desktop execution uses
that seed. Headless replay uses seed 1 as an explicit replay policy.
Each RND consumes one unsigned 32-bit word, including equal endpoints.
SET2 defaults to zero. Signed 64-bit endpoints are sorted, and the result
is `low + word % (high - low + 1)` with native wrapping arithmetic.
The whole 64-bit range wraps the divisor to 0. The engine then crashes
in `__allrem` (Four-leaf `0x424b82`, `0x434ae9`). The VM takes the
remainder as 0, as for the divisors 1 and -1 beside it, so the result is
the low end. The word is still consumed.

**Observed and derived (555).** `VARINFO STRFIRST` returns the earliest
index with the smallest string in the inclusive NO..NO2 range. It compares
unsigned bytes up to NUL. Reversed ranges return NO. Numeric storage leaves
the destination unchanged. Absent NO2 uses the first native dimension field;
an index outside allocated storage returns a fault.

`@10` is the read-only double constant π. The floating getter in each
tested executable loads the same binary64 value (`0x400921fb54442d18`).
The separate raw integer getter returns zero for that slot.

**Observed (all six builds).** The evaluator picks a system getter from the
variable record's type, not from the mode. Euphoria's `ysv.ybn` declares
slot 10 as FLT, and its loader writes that type into the record
(`0x44077C`). Both stacks therefore call the floating getter. The integer
stack truncates PI to 3 in mode 1, mode 3 and array indices; modes 2 and 4
keep PI (disc build integer push `0x41B38C`). The raw integer getter is
reached only by direct integer-cell reads outside the evaluator
(`0x43D70C`). The VM exposes the double, and each stack converts it.

| YSTB | Float getter and constant | Raw integer getter's slot-10 return | System `LET` branch |
| --- | --- | --- | --- |
| 247 | `0x410708 → 0x4755e8` | `0x410da1` | `0x42327c → 0x42381c → 0x4238e2` |
| 290 | `0x4118e8 → 0x4a51d8` | `0x411fea` | `0x42f08e–0x42f120` |
| 481 | `0x44a374 → 0x590e70` | `0x44b194` | `0x4467de–0x446820` |
| 500 | `0x41acd8 → 0x55e1e8` | `0x41b33e` | `0x437df2–0x437e95` |
| 555 | `0x447d58 → 0x579c68` | `0x448b00` | `0x443d80–0x443dc2` |

**Observed.** The constant is loaded directly from the executable. A
floating assignment to the slot returns without a write. **Derived.**
Subsequent reads of `@10` keep the same double value.

`MATH3D` projects a sprite's position and scale into four cells in its
`FLT` operand. The VM performs the calculation for all hosts. See [MATH3D](math3d.md).

### Evaluation stacks

**Observed (all six pinned builds of the five versions).** The evaluator
core keeps an integer stack and a floating stack. A mode byte set by the
entry wrapper selects one for the whole postfix stream. 247 and 290 use
the floating stack for mode 2. 481, 500 and 555 use it whenever
`mode & 1` is 0. Array indices always use the integer stack. An emulator
ran 25 literal expressions under modes 0 to 4, at index depth 0 and 1,
in each build.

- Each operand converts as it is pushed. The integer stack truncates a
  floating operand with FISTP: `0.9 + 0.9` is 0 and `5.5 / 2` is 2. NaN
  and values outside `i64` become `i64::MIN`. The floating stack loads an
  integer with FILD: `5 / 2` is 2.5.
- On the floating stack, `&`, `|` and `^` pop the right operand and keep
  the left one, as `%` does: `7.75 & 2` is 7.75. Comparisons, `&&` and
  `||` give 1.0 or 0.0. An unordered compare sets ZF and CF, so with NaN
  `==`, `<` and `<=` give 1.0, and `!=`, `>` and `>=` give 0.0.
- In 481, 500 and 555, `string` formats with `_i64toa` on the integer
  stack and with `sprintf("%f")` on the floating stack, so `7.5 string`
  gives `7.500000` (Erewhon `0x4280d8`, euphoria 1.02 `0x41bc98`, Drapri
  `0x4220f8`). 247 and 290 have no `string` or `number` handler. Those
  tokens reach the default handler, which reports diagnostic `0xDBBBE`
  (Eroge `0x413538`).
- The runtime's `%f` keeps 17 significant digits, then rounds that text
  half away from zero to six places. `0.0078125` gives `0.007813` and
  `1e120` gives `99999999999999998` followed by zeros. An exact `-0.0`
  gives `0.000000`, while `-1e-7` gives `-0.000000`. NaN gives `1.#QNAN0`,
  the x87 indefinite NaN `-1.#IND00`, and the infinities `1.#INF00` and
  `-1.#INF00`. From `1e121` the text exceeds the 128-byte buffer and
  overruns it. The VM returns the whole text instead.

**Observed (all six builds).** Entry wrappers pick the mode from the
argument type through per-type tables. Types 1 and 3 select mode 1, and
types 2 and 4 select mode 2. String consumers use mode 3, or mode 4 for
type 4 in 481, 500 and 555. No entry sets mode 0. The type-0 slot is
empty, so a type-0 expression consumed as a value calls address 0.
Destinations, declarations and YSVR string initializers evaluate on the
integer stack. Integer-result entries convert a floating result with
FISTP (Eroge `0x411220`). An integer destination, call register or
command operand therefore receives `i64::MIN` for an invalid value.

**Observed (481, 555).** LET evaluates its destination first. When the
variable record has type 2, at slot 1000 or above and not a whole array, it
evaluates the value with an all-floating table whatever the value's type
(Erewhon `0x8096CC` at `0x44635b`, Drapri `0x872608`). It then applies the
assignment operator. System variables, whole arrays, integer variables
and the other versions use the table for the value's type.

**Implementation.** The VM follows these rules in the five versions and
accepts type 4 only in 481, 500 and 555. Known differences remain:

- A type-0 expression consumed as a value uses the integer stack.
- A string consumer given a type-2 expression uses the floating stack.
  The original uses mode 3.
- `string` prints a negative NaN other than the indefinite one as
  `-1.#QNAN0`. That form is inferred, not observed.
- 500's floating `number` handler leaves the result cell unwritten, so the
  original keeps the previous floating result. The VM pushes the integer
  conversion as a float.
- In 481 and 555, a bare type-3 task argument assigned to a float
  variable keeps its text, which the variable then converts. Whether the
  floating LET table reads it differently is unverified.
- 247 and 290 still evaluate `string` and `number` tokens.

### Default version 500 precision

Paired 500 addresses in this subsection are **1.02 / disc**, in that order.
Single addresses use the disc build unless marked 1.02. Numeric rules such as
division by zero are independent of the arithmetic precision selected by the
renderer.

**Observed.** The default 500 Direct3D renderer leaves the main thread's
x87 control word at `0x007f`: 24 significant bits, nearest-even rounding.
Sound and image workers retain `0x027f` (53 bits). The sampled 247, 290,
481 and 555 builds also retain 53 bits. Renderer configurations 2 and 3,
which do not create this device, are outside this implementation.
Every host uses the VM's single main-thread precision selection.

**Observed and derived (both 500 builds).** Each floating add, subtract,
multiply and divide rounds after loading the binary64 operands.
`959.9999997 + 0.0` becomes 960 before integer conversion. Literal loads,
FILD, negation, comparison and binary64 stores do not themselves narrow
precision. The shared kernel retains residuals at double-rounding ties
and keeps an exponent separately when a single operation can escape
binary64. It does not convert through binary32. Hardware comparisons
covered 8,991,437 finite arithmetic/root inputs and 8,000,008 signed-integer
coordinate conversions without a bit difference. This is not exhaustive.

**Observed (500, 1.02 / disc addresses).** Expression wrappers
`0x41a670` / `0x41a574` and `0x41a720` / `0x41a624` select integer or
floating evaluation for the whole postfix stream. Array indices use integer
evaluation. Thus `5 / 2 + 0.5` is 3 in floating mode; `0.9 + 0.9` is 0
in integer mode. FISTP truncates and returns integer-indefinite (`i64::MIN`)
on invalid input. The integer-result wrappers `0x41a6a0` / `0x41a5a4`
apply that rule even when the expression uses floating evaluation.
For example, floating-mode `2^62 * 2` becomes `i64::MIN` at an integer
command operand or destination. This rule also covers integer declarations,
typed call registers and renderer operands. The other versions follow the
same rule; see [Evaluation stacks](#evaluation-stacks).
Floating `/0` returns zero (`0x41c554` / `0x41c458`). The zero test is
unordered, so a NaN divisor also returns zero. Floating `%` discards its
right operand without calculating a remainder (`0x41c608` / `0x41c50c`).
The number operator uses a wrapping decimal integer-prefix parser,
including C whitespace and an optional sign (`0x41bdb8 → 0x456bfe` /
`0x41bcbc → 0x4569fe`). `"1.5"` and `"1e6"` both give 1.
These literals and conversion operators do not use decimal strtod.

Compound `/=` and `%=` follow the same rules in every version, at
different handler addresses; see [Expression evaluation](#expression-evaluation).

**Observed (one manual cross-version round, extended later).** The same
seven synthetic operand pairs matched 500's floating division and remainder
behavior in the following original handlers. A later emulator run of the
handlers of all six pinned builds agreed on 304 operand pairs, NaN divisors
included. Only those two expression operators change; their 53-bit
arithmetic precision is retained.

| YSTB | Division | Remainder |
| --- | --- | --- |
| 247 | `0x411e68` | `0x411f14` |
| 290 | `0x4131e4` | `0x413298` |
| 481 | `0x428cf0` | `0x428da4` |
| 555 (Drapri) | `0x422d30` | `0x422de4` |

Integer conversion and the stack choice were closed later; see
[Evaluation stacks](#evaluation-stacks). 247 and 290 have no number
operator. **Observed (555, Drapri).** The explicit `number` operator
checks an exact lowercase `0x` prefix at `0x422238` and `0x4223d2`.
Its helper at `0x422468` reads 1-16 leading ASCII hexadecimal digits;
it stops at the first other byte and returns -1 for no digits or more than
16 digits. The shift/add loop at `0x42259b` preserves 64 bits, including
the sign bit. The caller formats the signed result and reads it with
`_atoi64`. The VM reports rejected hexadecimal prefixes as invalid
expressions. This branch does not change implicit string conversions.
The 481 number operator and the rest of the 555 conversion chain remain
Open: Drapri `0x422218` calls `_atoi64`, or `strtod` when decimal text
holds a period.
Compound division and remainder were closed later; see
[Expression evaluation](#expression-evaluation).

**Observed.** MATH SQRT uses caller-PC FSQRT at 1.02 `0x4399f6` (disc
`0x4398fa`). CRT SIN, COS and LOG10 select 53 bits. Later instruction-level
checks found PC64 in the ordinary ATAN2 leaf; see [MATH](math.md).
The shared return at 1.02 `0x45d1e7` stores and reloads binary64 before
restoring the caller control word. The finite formatter uses integer
digit generation: 136 values under three formats gave identical text
at both control words on both builds. Its configurable format string
and exceptional formatting remain Open. WAIT (`0x444c98` / `0x444b9c`)
uses integer frames or adds integer milliseconds to timeGetTime. Timer
branches of the 1.02 getter `0x41ae90` also use integer subtraction.
Implemented YMV frame selection and movie timestamp rationals need no extra narrowing.
MOVIE DirectShow volume computes log10 at 53 bits before caller-PC
multiplications by 40 and 100. All raw values 0..256 produced identical
integer backend volumes under both control words on hardware and both
executables. Command volume and live initial gain share that conversion.
Ordinary sound-worker gain and pan calculations retain their existing precision.

**Derived and Open: software POW fallback.** The positive CRT path (`0x457389 → 0x45d040`,
disc `0x457189 → 0x45ce40`) retains caller PC through FYL2X, integer
splitting, F2XM1 and FSCALE. Normal bases `2^k` with integer powers and
resulting exponents in [-1022,1022] use an exact power-of-two result;
all 31,017 nontrivial combinations matched hardware. The software fallback
uses the existing powf result rounded once to 24 bits for other positive bases. This is an
approximation, not a claim of bit equality. Negative bases and exceptional
paths keep the previous behavior. Signaling NaNs and payloads are not modeled.

The earlier software POW measurement used seed `0x487fa5236123`, continued
between groups, against the hardware instruction sequence:

| Input group | Cases | Different | Rate |
| --- | ---: | ---: | ---: |
| Base [1,2), power [-500,500] | 3,000,000 | 123,747 | 4.1249% |
| Base exponent [-500,500], result exponent [-1000,1000] | 1,000,000 | 41,087 | 4.1087% |
| Base 1..1,000,000 binary64 ULPs above 1 | 1,000,000 | 41,494 | 4.1494% |
| Total | 5,000,000 | 206,328 | 4.12656% |

The largest observed difference was one PC24 ULP; this is not a bound for
other inputs. Base bits `3ff5f85ee96f6fd0` and power bits `c0571aa6a01259a0`
give hardware `3d4a62d8e0000000` and approximation `3d4a62d900000000`.
Overflow, underflow and error chains remain Open. Unicorn's transcendental
instructions are not a hardware oracle: base `3fff58d610000000`, power 1
also distinguishes their tie direction.

**Observed (static scan).** The nine bundles contain these MATH instructions
with a POW selector. Counts describe sites, not executions:

| YSTB | Sample | Scripts | POW sites |
| --- | --- | ---: | ---: |
| 247 | Four-leaf | 98 | 0 |
| 290 | Eroge! | 315 | 2 |
| 481 | Erewhon | 418 | 5 |
| 481 | Maggot Baits | 334 | 5 |
| 481 | Fraternite HD | 315 | 5 |
| 500 | euphoria | 576 | 9 |
| 555 | NEKO-NIN exHeart | 349 | 2 |
| 555 | Drapri | 292 | 2 |
| 555 | Sacrifice Villains | 273 | 5 |

The version totals are 0, 2, 15, 9 and 9 respectively.

## Call registers and text expressions

**Derived (247, 290, 481, 500, 555).** The command table names the typed
parameter and return lanes. Their slot offsets agree with same-family
subroutines such as `es._strmid`. Parameters and results are one-based.
Each type has its own lane and the registers are saved across nested calls.
The bundle's variable table declares arrays of 9, 11 or 17 elements including
the unused slot zero.
[YU-RIS system variables](https://yu-ris.net/manual/yu-ris/html/basic/svariable.html)

**Observed (task parameters).** The sampled 481 and 555 builds expose `TINT`,
`TFLT` and `TSTR` at `@67`, `@68` and `$69`. They belong to the task and remain
available inside nested `GOSUB` calls. Incoming `PINT` and return registers
belong to the selected call frame instead.

| Sampled script version | Task integer / float / string slots | Storage relative to the current task |
| --- | --- | --- |
| 247, 290 | No `TINT`, `TFLT` or `TSTR` operands in the checked command tables | Not established here |
| 500 | `@42` / `@43` / `$44` | `+0x78a0` / `+0x78f8` / `+0x7950`, plus the typed element stride |
| 481, 555 | `@67` / `@68` / `$69` | `+0x348` / `+0x3d0` / `+0x458`, plus the typed element stride |

Integer and floating elements occupy eight bytes. String elements are four-byte
pointers. Element indices are one-based. In the 481 and 555 layouts, the current
call-frame depth is a signed byte at task `+0x140`; frame pointers begin at
`+0x144`. These fields are separate from the task parameter lanes.

The integer parameter and return getters were checked with distinct nonzero
64-bit values in all eleven pinned executables. Task integer getters were
checked in both 500 builds and all seven 481/555 builds. The 481/555 float and string
getters were also checked with nonzero values in each of their seven pinned
builds: Erewhon, Maggot Baits, Fraternite HD, Drapri, both Neko-nin builds and
Sacrifice Villains. These are bounded getter checks with synthetic storage,
not complete native task executions.

For example, Drapri (`a5661c0ba64c`) selects integer slot 67 at `0x448395`,
float slot 68 at `0x447dc4` and string slot 69 at `0x42140b`. All three read the
task selected by `0x8723c0`. Its `TASK` handler writes `TINT` at
`0x4500c9..0x4500cf`, after clearing the task lanes at `0x45007e..0x4500ae`.
By contrast, integer slot 50 at `0x448800` interprets a variable handle and reads
the variable descriptor table at `0x8723c8`. Sharing the task's address space
does not make that handle reader a task parameter register.

**Observed and bounded (481, 555).** A direct one-dimensional task read also
depends on its consumer mode. Both `@` and `$` select ordinary access; the
descriptor selects the stored type. Integer mode truncates a floating task
value, floating mode keeps it, and string mode emits an empty result for a
numeric task value. A nonzero-index `#` read of these reserved task slots gives
numeric zero or an empty string without reading the task lane. A task string
read by a string consumer keeps its bytes.

Twenty-three direct index-1 cases were checked in each of the seven pinned
481/555 builds using the real expression initializer, evaluator and string
wrapper. They used valid synthetic descriptors and task storage. The string
wrapper's byte-copy import had an explicit memory-copy stand-in. Script argument
mode 3 uses native wrapper mode byte 4; numeric modes use bytes 1 and 2.
Integer consumption follows FISTP truncation, including `i64::MIN` for invalid
or out-of-range conversion. NaN, both infinities and the representable values at
and beside both signed 64-bit limits were checked for both ordinary prefixes in
all seven builds.

The implementation applies this projection only to a final direct task place.
Expressions that already consumed a modern task value, including arithmetic,
explicit conversions and task-valued indices, report Unsupported. Numeric
consumption of a task string also reports Unsupported. Their complete native
semantics remain open. `#` at index zero and backtick access retain their previous
paths and remain open. This change does not extend the 500 implementation or
establish scalar, whole-array, multidimensional, invalid-index or write behavior.

**Derived (290, 481, 500, 555).** `_` evaluates its operand and inserts the
result as text. In the sampled bytecode the implementation of line controls
uses a two-byte sequence assembled from the 256-entry character table.
The table is at slot 64 in 290, 75 in 500 and 127 in 481 and 555.
The same 256-entry string array is at slot 62 in 247. The terminal display
ignores the three observed control sequences `ef f0`, `ef f2` and `ef f3`.
The 500 sample also uses `_` to insert a regular array element, which is
evaluated and printed like any other expression result.
[YU-RIS text expressions](https://yu-ris.net/manual/yu-ris/html/basic/basic.html)

## Branches and loops

**Derived (247, 290, 481, 500, 555).** Branch addresses resolve through
the decoded script layout. A false condition continues at the next
alternative or the closing `IFEND`. The compiler places `IFBLEND` after a
completed arm to jump over the remaining alternatives. A jump uses the
label's IF and LOOP depths to unwind exited blocks.

**Observed and derived.** `LOOP` enters with a one-based counter, skips its
body for zero iterations and uses `-1` for an unbounded loop. `LOOPEND`
and `LOOPCONTINUE` advance the counter. The `LV` operand on block
breaks and continues selects an enclosing level. The manual specifies
a nesting limit of 64. [YU-RIS LOOP reference](https://yu-ris.net/manual/yu-ris/html/control/loop.html)

## Product commands and external text

**Observed (290).** In `eroge~.exe` the branch at `0x43db7b` selects
`COM=1` and jumps to `0x43f830`. This block passes an embedded 64-bit
number to `0x429898`. Ghidra identified the callee as a bounds-checked
numeric variable writer. The game's bytecode checks the returned engine ID.
The terminal host reads the immediate from the local PE32 code section
when it recognizes a unique dispatch.

**Observed (555).** The two external-text bundles use opcode 98
(`TEXT FILE/LET`) in `yst00054.ybn` and `yst00055.ybn` at offsets
`0x24` and `0x30`. They read the resulting rows through a handle in
`V$52`. Their macro path also reads typed rows through `V@50`. The
compiled scenario lexer passes story text to `es.ScenarioAddText`.

**Observed (555).** Ghidra located the YSTB loader in `nekonin.exe` at
`0x450dc5`. It reads the handler table at `0x794a80`. The opcode 98 entry is
set at `0x4635d4` and points to the `TEXT` handler at `0x4529f8`. That handler
appends CRLF to the input at `0x452c51`. It writes each row ending in CR
through `0x45bc9c` and follows the last row with an empty string. A physical
blank line still contains its CR token.

**Derived (555).** The host reads the game's `pac` archives and the VM stores
the CR-terminated Shift-JIS rows in the destination array. The scenario lexer
uses CR to end a token. The compiled reader uses an empty string to end the
file. The terminal emits the argument passed to `es.ScenarioAddText` after
the callback returns. The lexer has already taken out macro operands and
record IDs by that point. Speaker names embedded in the dialogue remain.

### Registered resources within version 555

**Observed.** Neko-nin Japanese disc and Steam can register memory resources
through `FILEACT CGCASH=1..4` (bank = value minus one). `SOUNDCASH=1` uses
bank 0 with the sound flag. The disc handler calls `0x43e104` at
`0x43dab9`, `0x43dad0`, `0x43db09` and `0x43db23`. Each bank holds 512
entries before replacing its oldest entry. A hit already in the selected
bank moves to the end. The only direct caller of the removal helper
`0x43e484` is that move path at `0x43e1c5`. It frees the old name and shifts
entries; it retains the data and count for reinsertion. It is not a separate
script command that unregisters a resource.

**Observed.** Drapri instead queues `CGCASH` at `0x43dcf2..0x43ddde` when
its cache-enabled setting is nonzero. The consumer `0x417de8` calls
`0x417f09`, which caches decoded bitmaps with a 128-entry bank limit.
Its reorder helper `0x418504` has one direct caller, `0x418064`. The
declared `SOUNDCASH` argument has no presence read in this handler.

**Observed.** The generic resource reader treats registered kind 4
differently. Neko-nin's `0x40bbd8` copies the registered byte length into a
new buffer and succeeds. Drapri's `0x40bc29`, case `0x40bd79`, reports a
failure and returns -1. The distinction also occurs in the resource dispatch
used by CSV, CSVINFO, YMV and YSTB loading. A complete TEXT-handler probe
with explicit resource and variable-writer stand-ins isolates this branch;
it does not establish equivalence of the file and archive backends.

**Derived; host boundary.** These registrations are script-reachable. The VM
completes `CGCASH` and `SOUNDCASH` without registering anything; readers load
the same bytes from the game data. No synthetic registration API is provided.
Modeling the caches must account for raw versus decoded caches, bank
selection, eviction, reorder ownership and dependent readers together.
**Open.** `SOUNDCASH=0`, indirect clearing of banks, shutdown ownership and
the Drapri kind-4 read failure have not been modeled. See
[file actions](#file-actions) for the other FILEACT branches.

**Open (build comparison).** Matching IF/GOSUB/RETURN handler instructions
do not establish the entire VM. The additional 555 checks reached the
argument switches at Drapri `0x42557a` and Neko-nin `0x421baa`; switch bounds,
variable/address mappings and indirect callbacks remain open. Their YSTB
loaders are `0x450dfd` and `0x450dc5`. The corresponding 481 loaders are
Erewhon `0x4531b5`, Maggot Baits `0x452c7d` and Fraternite HD `0x4531b5`.
Full fetch/scheduler and cross-stack restoration equivalence remains open.

**Observed and inferred (555).** In `nekonin.exe`, `PRODUCT COM=21` branches
to `0x45a2e4` to normalize a path and enumerate entries. The `COM=23` helper
at `0x45be34` counts bytes up to NUL and writes each length, including a
trailing zero. The VM uses managed variable handles for these calls.
`COM=22` at `0x45ab18` is a separate native tokenizer. The VM follows the
Drapri copy described [below](#scenario-tokenizer). In `drapri.exe`,
`COM=21` lists directory entries through `0x45a61d`. `COM=24` scans the
archive index through `0x45bc00`. Its inner loop at `0x45bd36` walks the
stored YPF records in index order. Both populate the name array `$14` and
count `@15`. `COM=29` reads the resource-mode flag at `0x459e31`.

Packed path results use backslashes. Drapri normalizes the directory at
`0x45a028` before the archive scan. The VM applies this conversion at
Shift-JIS character boundaries. These names also identify a scenario's
saved read flags; a forward slash would make that lookup miss.

The 555 `COM=29` query uses a host resource-mode flag. The CLI sets it when
an indexed archive contains `ysbin\yscfg.ybn`, ignoring ASCII case, as
Drapri does at `0x4640d1`. This selects archive path enumeration instead of
loose names. Minimal hosts report loose mode. Embedded EXE resources are
not registered by the CLI; their separate mode writer at `0x411081` is not
implemented.

The nine sampled titles cover 11 executable builds. In all 11, the DWORD
in PE resource `YS_RES/201` equals the executable's file length. Drapri's
probe at `0x411044` uses that value as an offset and requires an appended
`YSER` container before setting embedded mode. None of these builds has
that container, so embedded EXE resource mode remains untested with a real
payload.

For folders with only packed assets, the host preserves that index order
and keeps the first occurrence of a duplicate name. These indices become
the script's saved scene-file numbers. Loose and mixed folder lists retain
their previous ordering. Native resource-mode selection and mixed-install
enumeration equivalence remain unverified.

### Scenario tokenizer

**Observed (555 Drapri).** `PRODUCT COM=22` at `0x45a874` splits one line of
scenario source into tokens. `PSTR` holds the line, `PINT` the token text
array and `PINT2` the kind array. `LET` receives the count. An optional
`PINT3` keeps the block-comment state between lines. The VM follows the same
state machine:

- A word starts with a digit, `-`, an ASCII letter, `_`, `.` or a Shift-JIS
  lead byte. It continues through letters, digits, `_`, `.`, `/` and
  double-byte characters. Its kind is 32.
- A quoted string ends at the next `"` or CR and keeps both ends. Its kind
  is 31.
- Spaces, tabs and `;` produce no token.
- `\`, `(`, `)`, `,`, `@`, `$` and `#` have kinds 51 to 57. `#=` is one `#`
  marker: the branch at `0x45b260` writes `#` and advances the cursor by two
  at `0x45b2e1`.
- `++` is 11 and `+=` is 12. The `-=`, `*=` and `/=` branches test `+` again,
  so they are never taken. `-` starts a word and a `/` after a word continues
  it. `*`, `=` and any other `/` are one-byte tokens.
- Every other byte, CR included, is a one-byte token of kind 16.
- `//` ends the scan with a kind-0 CR token. It leaves the stored comment
  state unchanged.
- `/*` opens a comment that can span lines. Inside it, each CR is a kind-0
  token. `*/` writes the comment text at the next index without a kind and
  without counting it.
- A word or quoted string still open at the end of the line is dropped.
- Writes past the end of either array are skipped. A text cell that is not a
  string is an error.

The scenario parser in `yst00053` counts text lines from these kinds.
Startup loads a file's saved read flags (DNO 1001) only when its count is
above zero. The VM's counts equal the original's stored counts for all 35
scenario files. A VM startup on a save folder written by the original
rewrites `kidoku.sd` with the same six records as the original.

**Derived (555 Drapri).** Code at `0x4595c6` copies `PSTR` with `strcpy`
into a 1,024-byte global buffer at `0x5cd620`. The tokenizer copies each
token through a 4,096-byte stack buffer. Neither copy checks the length. The
longest line in Drapri's scenario files is 181 bytes. `PINT3` is read through
`0x459490`, which reads integer storage for variables from 1000 up. A float
variable has no integer storage. An omitted `PINT3` reads variable 0. Drapri
passes an integer variable.

**Host policy.** The VM accepts lines and tokens up to its 1 MiB string
limit. Like the native string copy, it ends the line at the first NUL byte. A
float `PINT3` is read like any integer operand: it truncates toward zero,
saturates at the integer limits and reads NaN as zero. The new state is
stored back as a float. Without `PINT3`, each line starts outside a comment
and no state is stored.

## File actions

**Observed.** One FILEACT chain appears in 290 eroge `0x42a8d8`, 481
Erewhon `0x440c74` and Maggot Baits `0x4409c4`, and 555 Neko-nin
`0x43d808`, Drapri `0x43da8c` and Sacrifice `0x43dd00`. The parser
evaluates every operand first. Presence selects a branch; a value of 0
still selects it. The handlers ignore the Windows API results of the file
steps.

1. Cache requests (`CGCASH`, `SOUNDCASH`) and the bitmap export (`ID`;
   290 also `NO`) come first. A missing export node reports diagnostic
   101250 and ends the command.
2. `CREATE` calls CreateDirectoryA on each prefix of FOLDER that ends before
   a single-byte `\`.
3. `COPY` calls `CopyFileA(FILE, FILE2, FALSE)`, which replaces the
   destination.
4. `DELETE` calls DeleteFileA on FILE and RemoveDirectoryA on FOLDER, each
   when present.
5. `EXEC` passes FILE and PARAM to ShellExecuteExA with SW_SHOWNORMAL.
   `EXEC2` also waits for the started process.

**Observed (EXEC).** In the 290, 481, 500 and 555 handlers, EXEC and
EXEC2 read `*FILE` first, so a missing FILE dereferences a null pointer, and an empty FILE
starts nothing. EXEC wins when both are present. Both fill
SHELLEXECUTEINFOA with a NULL verb and directory, the main window,
`SEE_MASK_NOCLOSEPROCESS`, FILE and PARAM. EXEC ignores the result and
never closes the process handle. EXEC2 then waits with
`WaitForSingleObject(INFINITE)` on the script thread when `hInstApp` is
above 32. PARAM is passed unchanged. FILE gets the separator rewrite of
the other paths, so a URL reaches the shell with backslashes. Builds
differ in when FILE is lowercased:

| Build | FILE lowercased | Evidence |
| --- | --- | --- |
| 247 Four-leaf | When read | `0x421130` |
| 290 eroge | When read | `0x42a916` |
| 481 Erewhon, Maggot Baits | When read | `0x440cb2`, `0x440a02` |
| 500 euphoria | When read | `0x432952`; disc build `0x432856` |
| 555 Neko-nin, Drapri | When read | `0x43d846`, `0x43daca` |
| 555 Sacrifice Villains | Only before CGCASH (nonzero), SOUNDCASH, the export, COPY and DELETE | `0x43df92`..`0x43e20a` |

Four-leaf `0x4211ec` differs. It checks the `_splitpath` extension of
FILE. `.exe` runs CreateProcessA on FILE, followed by a space and PARAM
when PARAM is present. Anything else goes to
`ShellExecuteA(NULL, "open", FILE, NULL, NULL, SW_SHOWNORMAL)`, so PARAM
is ignored. A failure in either path reports diagnostic 108000 and ends
the command.

**Observed (Drapri).** `0x464dac` lowercases FILE, FILE2 and FOLDER in
place, and `/` becomes `\`. Both steps skip CP932 pairs. FOLDER gains a
trailing `\` unless a single-byte one already ends it after its first
character. CREATE without FOLDER dereferences a null pointer. The export
looks up node `ID` or `ID.IDNO`. The default format is PNG; `BMP=1`,
`PNG=1`, `JPG=1` and `WEBP=1` select a format, the later one winning. The
writers are BMP `0x43e7d0`, PNG `0x43e74c` (SET 0..9, default 5), JPG
`0x43e4fc` (SET 1..100, default 90) and WEBP `0x43e3d4` (SET 0..101,
default 90). `0x4409e8` appends the extension when FILE lacks it.

**Observed (247 and 500).** Four-leaf `0x4210f4` has no CREATE, and its
DELETE calls only RemoveDirectoryA on FOLDER. It lowercases FILE, FILE2
and FOLDER and turns `/` into `\`, but adds no trailing `\` to FOLDER.
COPY is the same CopyFileA call. euphoria `0x432914` (disc build
`0x432818`) follows the chain above, except that DELETE first appends
`.sd` to FILE unless FILE already ends with `.sd` in any case. A later
EXEC in the same command sees the longer name.

**Observed (JPEG writer).** The JPG writer (Drapri `0x43e4fc`) passes RGB
rows to the IJG libjpeg 6b that the engine links statically. It changes
only the quality, through `jpeg_set_quality(SET, TRUE)`. The library
defaults give:

- a JFIF 1.01 APP0 with no density unit and a 1:1 density;
- 4:2:0 sampling: Y at 2x2, Cb and Cr at 1x1, each chroma sample averaged
  over 2x2 pixels;
- the Annex K quantization and Huffman tables, one interleaved baseline
  scan and no restart markers;
- the accurate integer DCT, which `0x4a2748` selects.

A SIMD extension picks SSE2 routines at run time (`0x496c20`): color
conversion `0x4afde0`, the DCT `0x4ad5a0` and quantization `0x4ae3b0`. The
color conversion uses the C code's constants. eroge (290) has no SET or
WEBP operand, and its JPG writer always uses quality 90. It reads the
bitmap's bottom-up rows, so the file is upright. The writers in eroge
`0x42b5a8`, euphoria `0x433714` (disc `0x433618`), Erewhon `0x441aa4`,
Maggot Baits `0x441604`, Neko-nin `0x43e64c` and Sacrifice Villains
`0x43e7b0` link the same library code. Four-leaf (247) has no JPEG writer.
Fraternite was not inspected.

**Derived (SSE2 quantization).** `0x4ae3b0` multiplies by the reciprocals
that `0x4a2544` computes. A model of both equals the C division for every
table value and every coefficient below 15996 in magnitude. Coefficients
of 8-bit samples stay within 8192. The SSE2 DCT and downsampling were not
modeled. The host follows the C code, which reproduces the 3x2 sample.

**Observed (scripts).** Save menus delete and copy `.sd` files in the save
folder. Drapri also creates that folder at startup and deletes its
temporary selection saves. `ID` exports screenshots and wallpapers outside
the save folder; no sample script reads an exported image back.

The nine sample games contain 34 EXEC calls and no EXEC2:

- Every game has a debug routine, `es.OpenScriptFile`. It passes the
  program associated with the script source and editor-specific PARAM.
- Title and system menus open web pages. Most use `FILE="IExplore"` with
  the URL in PARAM: eroge, euphoria, Erewhon, Maggot Baits, Fraternite and
  the `ES.STARTWEB` mode 0 in Neko-nin and Drapri. Sacrifice Villains
  passes its page in FILE (`ES.STARTWEB` mode 1).
- The same routine passes local files in FILE: Erewhon `manual.html`,
  Neko-nin and Drapri `readme.txt` under the working folder (`$104`).
- Neko-nin and Drapri create and then open the folders they export system
  voices and wallpapers to. They sit under `$103`, the engine's folder
  (Drapri getter `0x4212e0`, case 103), unless a folder dialog moved them.

**Derived; host boundary.** The VM normalizes the paths and sends CREATE,
COPY and DELETE in native order through `Host::file_action`. The CLI host
performs them only inside the save store. It accepts the store folder
itself and flat file names directly in it, using the FILEINFO prefix rule.
Filesystem errors are ignored, as in the engine. Any other path ends the
command at that step, and FILEACT counts as unsupported. A DELETE after a
COPY that was not performed therefore never runs. CGCASH and SOUNDCASH
complete without effect. Bitmap exports use the host writers below.

**Host implementation (bitmap exports).** ID selects an untransformed CPU
bitmap. In 481/555, IDNO selects its numbered child; 290 uses NO and may
select a numbered child with no ID. The default is PNG. BMP, PNG, JPG and
WEBP select only when equal to 1, in that order. The host receives the
clamped SET value and the normalized FILE with its selected extension.
Later file steps see that extended name. A missing source ends this command.
A missing FILE also ends it safely instead of dereferencing the native null
pointer. Exporting groups, textures and YMV sources remains unsupported.

BMP writes 24-bit RGB. PNG writes RGBA and honors compression levels 0..9. When the bitmap has no
alpha flag, it first sets the stored logical alpha bytes to 255; the flag
stays clear. This preserves the observed Drapri PNG DLL side effect. JPEG follows
the libjpeg writer above at quality 1..100 and ignores alpha.
WebP always writes lossless RGBA with the existing encoder. This agrees with
the native SET=101 mode's compression kind; native SET=0..100 uses lossy
compression instead. Those quality values still produce an image here, but
do not change its lossless encoding. The bounded BMP comparisons have identical decoded pixels, with a different
pixel-array-size header field. PNG compression streams differ. The
bounded comparison's 3x2 JPEG at quality 90 is byte-identical. No native
sample covers other sizes, qualities or builds yet. The bounded
Drapri checks cover its PNG writer at `0x43e74c` and YSPNG ordinal 3: both
alpha states, compression 0/5/9, and the mutated source cells. They do not
establish other builds' DLLs or a complete desktop export flow.

Desktop play exports below the game folder. YURIS_EXPORT_DIR redirects
those game-relative names to a separate writable root. Names in the engine's
save namespace use the active physical save store, as COPY/DELETE do. Automated rendering
exports only with that explicit root. Absolute FILE paths must lie below
the game folder before they can be redirected. The host creates output
subfolders, rejects parent traversal, device names and existing descendant
links, and replaces an old image only after successful encoding. An I/O
failure records the stub and an export diagnostic; later file steps do not
run. The existing save-folder boundary of COPY/DELETE is unchanged.

CREATE without FOLDER is skipped, and COPY and DELETE still run in order.
The engine crashes there instead. No folder is named, so a player cannot
tell that one was not made, and no stub is recorded.

The VM hands EXEC on, after the file steps, only as a web page or a local
path. A page is `http:` or `https:` in printable ASCII without spaces or
quotes (`FileAction::OpenUrl`). A path has no URL scheme, network or
device prefix, or control characters (`FileAction::OpenFolder`).

- With an empty or missing PARAM, FILE is classified, in the spelling
  the engine gives the shell. For that the VM asks
  `Host::file_action_case` when the build lowercases FILE. If the host
  does not know and the two spellings differ, a page stays a stub. A
  path goes on lowered, because Windows paths ignore case.
- With PARAM, only Internet Explorer is accepted: FILE whose name is
  `iexplore` or `iexplore.exe` in any case, after any folder. Its PARAM
  must be a page by the same rule, and it is handed on as written. Any
  other program or PARAM stays a stub.
- 247 runs an `.exe` with CreateProcessA on FILE, a space and PARAM, so
  only `iexplore.exe` with a page in PARAM is handed on. Other names go
  to ShellExecuteA, which drops PARAM, so FILE is classified alone.
- EXEC2 stays a stub.
- From 290 on, an empty FILE completes without effect and without a stub,
  as in the engine. In 247 it stays a stub; that engine passes the empty
  name to ShellExecuteA.
- A missing FILE is handled as an empty FILE, after the file steps. The
  engine reads a null pointer there and crashes: 290 to 555 read `*FILE`,
  and 247 passes it to `_splitpath` (Four-leaf `0x421310`). EXEC and EXEC2
  start nothing. 290 and later record no stub. 247 records the stub of its
  failed open of an empty name. No program or page is named, so a player
  cannot tell that nothing started.

The CLI host finds the build by the instructions that load FILE, which are
unique in each sample program. Only programs with a 555 text outline count
in 555, because Sacrifice Villains comes with a 481 installer that lowers
FILE on read. All nine sample games are identified.

In desktop play on Windows, the CLI host opens a page with `ShellExecuteW`
and the `open` verb, spelled as the engine passes it.

- The call runs in a single-threaded COM apartment with OLE1 DDE off,
  entered and left around it. A thread already in the multithreaded
  apartment stays there. The main game window owns the call, as from 290
  on (247 passes none). Once that window is destroyed, the call has no
  owner, even before the run ends.
- A path opens only when it names an existing folder inside the game
  folder or the save folder of the run, once links and `..` are resolved.
  Relative paths start at the game folder. A path in the engine's save
  folder leads where the saves are kept, as for the other steps, so
  `YURIS_SAVE_DIR` and the mode 1..3 folders count.
- The shell gets the folder without the `\\?\` prefix. Read back, that
  path must name the same folder, so a name that ends in a dot or a space
  stays closed.
- A shell failure keeps the stub and writes `FILEACT shell diagnostic:`
  with the reason to standard error. The script goes on, as from 290 on.
  The 247 engine reports 108000 there and ends the command.

Other paths keep the stub, and so does EXEC in text, scan, capture and
oracle runs, so their output does not depend on the shell.

247 and 500 send their variants through the same host call. Their save
folder is the fixed `save\` (see [save records](save.md#startup-paths)).

**Open.** No original run is paired with these effects here. The Drapri
kind-4 read failure for cached names, eroge's diagnostic for a missing
cached file, paths beyond MAX_PATH and a null COPY name are not modeled.

## Native stubs

`MOVIE`, `MOVIEEND` and `MOVIEINFO` have versioned state and duration-based
completion. See [movie commands](movie.md). The separate 555 MOVIE2 family
retains its stubs; the twelve-archive census found no uses.

The 555 desktop host distinguishes system close requests from direct window
destruction. Mode 0 publishes the script close flag; mode 2 ends the game.
Direct `WM_CLOSE` bypasses that gate. Mode-3 secondary destruction only retires
that view. Mode-1 confirmation and complete native shutdown remain open.
See [window close routing](menus.md#closing-game-windows).
`VisualResult::Closed` ends execution with `Stop::Closed` before the query's
result is assigned. A dialog that closes its host cannot fall through to the
next window query or script instruction.

| Command or query | Headless behavior |
| --- | --- |
| `CG`, `CGACT`, `CGEND` | Track layer state and skip drawing. |
| `FONT`, `WINDOW` and their end commands | Skip rendering and window effects outside the supported host paths. |
| `YMV`, `YMVEND`, `YMVINFO` | Load and query versioned animation sources. FRAME updates CG dimensions in text mode and draws a JPEG frame in graphical hosts. See [YMV](ymv.md). |
| `SOUND`, `SOUNDEND`, `SOUNDINFO` | Maintain versioned sound state and query source metadata through the host. Headless playback uses a separate deterministic audio clock. `render --sound` sends ordered buffer requests to an offline mixer. See [sound](sound.md). |
| `WINDOWINFO` | Use configured width and height and report an active window. |
| `CGINFO ONMOUSE`, `ONMOUSE2` | Return -1 for a miss. The terminal synthesises a hit for the selected legacy button. |
| `CGINFO`, `FONTINFO`, `TEXTINFO` | Return neutral values outside the supported layer queries. |
| `FILEINFO` | Check supported file and folder queries against the game data. Other queries return a neutral result. |
| `SAVEINFO`, `LOAD`, `SAVE`, `SAVEEND` | Use empty save state by default. An explicit writable host supports ordinary values and 481/555 memory banks and typed groups. Graphical hosts also support CPU bitmap records. See [save records](save.md). |
| `DIALOG` | Accept confirmation. INPUT writes DEFSTR to LETSTR and 1 to LET; this is a headless replay policy. |
| `PRODUCT` | Use zero, an empty string or no effect for private subcommands without a confirmed result. |
| `ERROR` | Store the low byte of each COM_* flag. The graphics host applies COM_CG to the confirmed absent-IDNO path. YMV file-load diagnostics bypass COM_YMV in 481, 500 and 555 and stop the scheduler; the host returns an error. See [YMV](ymv.md). Other command-specific diagnostic consumers remain open. |
| `FPS` | Desktop uses native fixed-point pacing and skip gates. Headless replay retains its virtual clock without physical pacing. |
| `DEBUGLIST` | Empty native release handler; no effect and no unsupported-command count. |
| `MENU`, `MENUEND`, `MENUINFO`, `MENUACT` | **Derived:** The 247, 290 and 555 VMs own menu definitions, deletion and queries. Desktop `WINDOW MENUID` binds their current snapshots. In 555, `MENUACT CONTEXT=1` queues an owned popup for the frame tail. 481, 500 and the 290 `MENUACT` retain the host fallback. See [menus](menus.md). |
| `FILEACT` | Without a writable save store, every file operation counts as unsupported. Cache requests alone complete. See [file actions](#file-actions). |
| `INPUT`, `MOUSE`, `SYSTEM` | Count unsupported presentation effects. Desktop input and supported SYSTEM effects use the live host. |

## Fixed headless answers

The terminal supplies these values to let the scripts run without desktop
devices. The original-engine column describes static evidence where available.

| Where | Terminal answer | Original engine |
| --- | --- | --- |
| `CGINFO ONMOUSE`, `ONMOUSE2` | -1 for a miss, 0 RGB or 255 alpha for a terminal-selected legacy button | A miss is -1. A hit returns RGB or alpha. |
| `@4` (all versions) | The host's sound-enabled result; configuration can disable the virtual device | Sound-device initialization supplies the result. The 247/290 getters expose the signed byte; later getters normalize it. See [sound configuration](sound.md#files-configuration-and-decoding). |
| `@132` in 555 | Starts at zero and retains script writes. Desktop menu commands publish their unsigned low 16 bits; exact size-reset system command 30001 publishes 30001. | The getter reads the shared 64-bit menu event. `LET` writes its full RHS and ignores compound operators. See [command events](menus.md#command-events). |
| `@1[0]`, `@1[1]` | The virtual clock in milliseconds | `[0]` reads system uptime and `[1]` uses an engine start baseline. |
| Texture-backend slot (`@113` in 481 and 555, `@61` in 500) | The host setting that gates texture drawing in 481 and 555. Zero in 500. | Erewhon `0x44a984` and Drapri `0x4482f0` read the device flag. euphoria 500 `0x41b06a` returns zero. |
| Colour-depth slot (`@52` in 247, `@54` in 290, `@62` in 500, `@114` in 481 and 555) | 32, a common display depth | These slots return `GetDeviceCaps(BITSPIXEL)`. Every sample reads it once, in a `<= 8` guard. The engine reads the DirectX major version through `@3`. |
| Left button | One press from a recognised wait or a menu hit, then a signed release count | The slot counts consecutive pressed or released frames. |
| Other keys, by slot and by virtual-key code | Never down, a release count from -1 | The same counters. Eroge draws the message shadow only while `@182` is negative (`yst00131.ybn:0x3cce`). |
| `PRODUCT COM=21`, `COM=24` in drapri | Write slots 14 and 15 from the host's asset list | COM=21 lists loose names. COM=24 lists archive paths. |
| `PRODUCT COM=29` in 555 | The host's resource-mode flag; minimal hosts use 0 | Drapri reads the byte at `0x87224c` to select loose names or archive paths. The CLI's supported scope is described above. |
| `DIALOG ... LET` | 1 | Win32 results map to one-based button positions. The native default comes from `DEFBUTTON`. |
| Mouse X/Y | Default script values | The engine polls and scales signed client coordinates before input events. |

Scripts under a source folder named `userdefine` define scenes with `WORD`
records (216 in euphoria). The terminal does not print those records.
