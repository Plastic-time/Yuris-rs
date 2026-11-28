# Text VM

## Design

The core runs decoded `Script` instructions against YSCM and YSLB. A program
counter identifies a script and instruction, and a call frame owns the return
address and local values. Instruction targets use the address conventions in
[YBN](ybn.md). The same interpreter can run game code and the game's E-ris
system scripts.

The core evaluates signed 64-bit integers, double-precision floats and
strings in their original Shift-JIS bytes. YSVR supplies initial values for
global, static and folder variables. Folder variables use the source folders
from YSTL, including ancestor folders. Frame-local declarations live in the
current call frame. Array storage bounds-checks each index and allocates cells as
scripts write them.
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

**Derived.** `GOSUB` creates fresh locals and saves the caller's next address.
`RETURN` restores the caller and publishes the result registers. An
operand-free `END` terminates execution.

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
left-button state. Its `es.SEL.A` arguments determine the enabled options.
The terminal stops when replay choices are exhausted or stdin
closes at a prompt.

**Derived.** Tasks keep separate call frames, incoming arguments and wait
positions. `TASK` starts or configures a task. An omitted ID selects the
current task. `E` and `A` govern whether it runs and `Z` gives its priority.
`TASKINFO` reports its availability, state and decoded position.
`TASKEND` removes it. `RESTART` requests another scheduler pass without
resetting the current script position. `nekonin.exe` sets the restart flag
at `0x450375` and checks it in the scheduler at `0x404231`.
`WAIT` advances a virtual clock and schedules the next runnable task.
`SYSTEMINFO SCRIPTNUM` and `SCRIPTFILE` use the indexed source paths.
The E-ris scripts read a file index starting at 1.
[YU-RIS TASK](https://yu-ris.net/manual/yu-ris/html/control/task.html)

**Inferred.** The terminal advances one frame wait by 250 virtual
milliseconds. This speeds up animation timers in a text session. The
headless input state advances ordinary clicks and retains writes to the
button count until time advances. An E-ris click wait can dispatch the
bundle's compiled click callback. The 555 text path requests this callback
after `es.TX.CLICK.PRE` returns. The movie selector's one-button mode uses
its own callback. Animations advance through the game's timer and sprite
tasks. The graphics host tracks layer IDs, dimensions and enable state.
Layers without explicit dimensions use the configured window size.

The VM stops at an operand-free `END`, a requested `--max-lines` limit or an
unresolved choice. It fails as stuck after 60 million instructions without
dialogue or a choice (`--idle-limit`); the count restarts at each dialogue
record and each answered choice, so a long play-through is not cut off. The
longest stretch measured on the nine samples was 24.8 million instructions,
Erewhon's boot to its first line; later gaps stayed under 6.7 million. When a
bundle lacks the title or story choice labels the terminal recognises, the
error names them. It bounds call and control
nesting at 64, the task queue at 256 and the unpacked script bundle at 64 MiB.
Expression stack growth is bounded by the argument's framed tokens. Unsupported
operations include the script and byte offset. The run summary counts
executed instructions, distinct commands, dialogue, choices and host stubs.

The opt-in suite checks script archive listings, extraction digests and
disassembly counts. It replays a fixed opening for each title. The original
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

**Inferred.** Integer arithmetic wraps at 64 bits. Mixed numeric operations
use floating point. Converting a string to a number reads a decimal value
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
the type's zero or empty value. The numeric `MATH RND` generator uses a
fixed seed for replay. Other supported `MATH` variants use standard
floating-point operations. [YU-RIS MATH](https://yu-ris.net/manual/yu-ris/html/math/math.html)

## Call registers and text expressions

**Derived (247, 290, 481, 500, 555).** The command table names the typed
parameter and return lanes. Their slot offsets agree with same-family
subroutines such as `es._strmid`. Parameters and results are one-based.
Each type has its own lane and the registers are saved across nested calls.
The bundle's variable table declares arrays of 9, 11 or 17 elements including
the unused slot zero.
[YU-RIS system variables](https://yu-ris.net/manual/yu-ris/html/basic/svariable.html)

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

**Observed and inferred (555).** In `nekonin.exe`, `PRODUCT COM=21` branches
to `0x45a2e4` to normalize a path and enumerate entries. The `COM=23` helper
at `0x45be34` counts bytes up to NUL and writes each length, including a
trailing zero. The VM uses managed variable handles for these calls.
`COM=22` at `0x45ab18` is a separate native tokenizer. The VM supplies the
leading label and macro classification used by the compiled index builder.
The remaining native token categories and `COM=24` enumeration details are
inferred. The corresponding `drapri.exe` dispatch can be traced from the
script filename pattern at `0x878b46`.

## Native stubs

| Command or query | Headless behavior |
| --- | --- |
| `CG`, `CGACT`, `CGEND` | Track layer state and skip drawing. |
| `MATH3D` | Keep the supplied inputs and outputs. |
| `FONT`, `WINDOW`, `SOUND`, `MOVIE`, `YMV` and their end commands | Skip rendering, sound and window effects. |
| `WINDOWINFO` | Use configured width and height and report an active window. |
| `CGINFO ONMOUSE`, `ONMOUSE2` | Return -1: no layer is under the cursor. |
| `CGINFO`, `FONTINFO`, `SOUNDINFO`, `MOVIEINFO`, `YMVINFO`, `TEXTINFO` | Return neutral values outside the supported layer queries. |
| `FILEINFO` | Check supported file and folder queries against the game data. Other queries return a neutral result. |
| `SYSTEMINFO TEXTNUM`, `SAVEINFO`, `LOAD`, `SAVE`, `SAVEEND` | Use empty history and save state. |
| `TASKINFO SCRIPTPOS`, `TEXTLINE`, `NEXTVOICE` | Return an empty saved position, zero text position and zero pending voice lines. |
| `DIALOG` | Use the first confirmation result. |
| `PRODUCT` | Use zero, an empty string or no effect for private subcommands without a confirmed result. |
| `RETURNCODE`, `TEXT` settings, `ERROR`, `FILEACT`, `FPS`, `DEBUGLIST`, `INPUT`, `MOUSE`, `SYSTEM`, `MENU`, `MENUACT`, `MENUEND`, `MENUINFO` | Count unsupported presentation, policy and desktop-menu effects. |

## Fixed headless answers

These values stand in for engine state the text session does not have. They
are **inferred** from how the scripts use them; the engine executables have
not yet confirmed them. Each one can change a branch, so each is listed here.

| Where | Answer | Why |
| --- | --- | --- |
| `CGINFO ONMOUSE`, `ONMOUSE2` | -1 | Four-leaf treats -1 as "not over". euphoria and Maggot compare against hover thresholds that default to 0, so 0 would mark buttons as hovered. |
| `@4` (all versions) | 1 | The bytecode treats 0 as "no sound device" and ends. |
| `@1[0]`, `@1[1]` | The virtual clock in milliseconds | Timers and animations compare against it. One frame wait adds 250. |
| The DirectX version slot | 9 | The scripts accept it as a usable renderer. |
| Left button (`@` scalar in the layout) | 1 on every fourth 250 ms frame, otherwise 0, unless the script wrote it this frame | Click waits poll it; a periodic press moves them on. |
| `PRODUCT COM=21`, `COM=24` in drapri | Write slots 14 and 15 | drapri's bytecode reads `$global[14]` and `@global[15]` after the call. |
| `PRODUCT COM=29` | 0 | Selects one of two enumeration branches in drapri `yst00051`. |
| `DIALOG ... LET` | 1 | Takes the first confirmation result; `DEFBUTTON` is ignored. |
| Mouse X/Y | Unwritten globals read as 0, 0 | Inside the window; hit tests use `ONMOUSE` instead. |

Scripts under a source folder named `userdefine` define scenes with `WORD`
records (216 in euphoria). The terminal does not print those records.
