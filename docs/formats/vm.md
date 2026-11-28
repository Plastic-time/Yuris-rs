# Text VM

## Design

The core runs decoded `Script` instructions against YSCM and YSLB. A program
counter identifies a script and instruction, and a call frame owns the return
address and local values. Instruction targets use the address conventions in
[YBN](ybn.md). The same interpreter can run game code and the game's E-ris
system scripts.

The core evaluates signed 64-bit integers, double-precision floats and
strings in their original Shift-JIS bytes. YSVR supplies initial values for
global, static and folder variables. Folder variables use the source folder
from YSTL. Frame-local declarations live in the current call frame. Array
storage bounds-checks each index and allocates cells as scripts write them.
Each call frame has typed slots for its incoming arguments and call results.

The host receives raw dialogue and handles presentation, input and read-only
asset access. The terminal host decodes dialogue for stdout. A choice will
pause the VM with ordered options. The CLI will supply a validated 1-based
selection from stdin or `--choices`, and the VM will resume through the
script's choice result. For external 555 scenarios, the host will load
`scenario/*.txt` and the VM will execute the supplied script lexer.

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

**Inferred (481).** A plain `GOSUB` without parameter operands enters with
fresh locals and returns to the next caller instruction. This covers the
opening's `es.POSDATA.SET` call. An operand-free `END` terminates execution.
Parameterized calls and their return slots remain open.

## Preview host

| Stage A override | Behavior |
| --- | --- |
| `es.S.GO` with `PSTR="ES.FIRST"` | Enter the bundle's `SCENARIO_MAIN` as the headless new-game step. The remainder of the boot and title flow is outside this preview. |
| `CG`, `WINDOW`, `ERROR.COM_CG` | Ignore the display requests and its error-policy setting. |
| `MAC.BG`, `es.SP.{CG,A,X,Y,Z,TR,TP,SET}.SET` | Skip background and sprite calls. |
| `es.WA.SET`, `es.SP.WA.SET`, `es.SP.NOP.SET` | Advance immediately. |
| `es.SND`, `es.BGMMODE.FLAG.SET`, `es.MakeLog`, `es.GSD.SAVE` | Skip sound, gallery flags, logging and persistence. |
| `TASKINFO SCRIPTPOS` | Assign an empty string to `LET`. The reached call stores a position for later use. |
| `RETURNCODE` | Advance with no output. |

Each executed override is counted on stderr. The preview stops at 20 WORD
records by default, at an operand-free `END`, or on an error. Run limits are
100,000 instructions, 64 nested calls, and a 64 MiB unpacked script bundle.
Expression stack growth is bounded by the argument's framed tokens.
Unsupported commands and expressions report the script and byte offset.
The full title flow, speaker handling, choices
and external 555 text are outside the current execution subset.

**Observed (481, stage A).** In the Japanese installation the preview
reached 20 records in 153 instructions.

The Erewhon regression covers five known script archives. It checks the
archive listing hash, YPF payload hashes in archive order, disassembly counts
and the first 20 output records. The source WORD records agree byte for byte
with MeguLit before terminal decoding. [Erewhon sample notes](../games/erewhon.md)

## Expression evaluation

**Derived (247, 290, 481, 500, 555).** The evaluator consumes the framed
postfix stream from the YBN decoder. Numeric and string literals, unary
negation and conversions, arithmetic, comparisons, logical operators and
bitwise operators use the documented expression operators. String addition
concatenates bytes. An index marker collects the preceding index values
in source order. [YU-RIS basic syntax](https://yu-ris.net/manual/yu-ris/html/basic/basic.html)

**Inferred.** Integer arithmetic wraps at 64 bits. Mixed numeric operations
use floating point. Converting a string to a number reads a decimal value
and yields zero for an unparseable string.

## Call registers and text expressions

**Derived (247, 290, 481, 500, 555).** The command table names the typed
parameter and return lanes. Their slot offsets agree with same-family
subroutines such as `es._strmid`. Parameters and results are one-based,
and both are saved across nested calls. The bundle's variable table declares
arrays of 9, 11 or 17 elements including the unused slot zero.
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
