# YBN script files

**Observed (247, 290, 481, 500, 555).** The magic and version occupy the
first eight bytes. Multibyte script fields are little-endian. The reader
supports the formats in this table. Version 500 in euphoria has split
YSTB sections and the earlier variable and script-list records.

| YBN version | YSTB sections | YSVR extension byte | YSTL text count | YSCF dimensions offset | YSCF caption-length offset |
| ---: | --- | --- | --- | ---: | ---: |
| 247 | Interleaved commands, resources | Absent | Absent | 20 | 48 |
| 290 | Interleaved commands, resources | Absent | Absent | 16 | 64 |
| 481 | Instructions, arguments, resources, lines | Present | Present | 16 | 76 |
| 500 | Instructions, arguments, resources, lines | Absent | Absent | 16 | 64 |
| 555 | Instructions, arguments, resources, lines | Present | Present | 16 | 76 |

## Interleaved YSTB (247, 290)

**Observed (247, 290).** The 32-byte header has magic and version at bytes
0 and 4, followed by three `u32` words at bytes 8, 12 and 16. The remaining
12 header bytes are zero in the samples.

**Derived (247, 290).** Those words are the command section length, the
resource section length and the absolute resource offset. The resource
offset is 32 plus the command section length. The two sections exactly
fill the file. Instructions contain a `u8` opcode, a `u8` argument count
and a `u32` source line. The descriptors immediately follow each
instruction. Most descriptors use the same 12-byte format as the split
layout. A RETURNCODE descriptor contains only the `u16` ID and the
type and assignment bytes in 247. Version 290 adds one `u32` word.
The reader preserves that word. Its meaning remains inferred.

**Derived (247, 290).** YSLB positions and type-0 IF, ELSE and LOOP
targets count bytes from the command section start. Every sampled label
and branch target resolves to the beginning of an instruction. Output
adds the 32-byte header to such addresses for absolute file offsets.

**Derived (247, 290).** XOR starts at lane zero for each of the two
sections. When the first command has a regular descriptor with resource
offset zero, its encrypted offset begins at byte 14 of the command
section. Rotating those four bytes into section order recovers the key.
The CLI validates possible witnesses against the command table and the
complete command section. Each sample bundle has one consistent key and
supplies it to scripts without a usable first descriptor.

## Split YSTB (481, 500, 555)

| Offset | Width | Field | Evidence (481) |
| ---: | ---: | --- | --- |
| 0 | 4 | `YSTB` | Observed. Signature. |
| 4 | 4 | Version | Observed. 481. |
| 8 | 4 | Instruction count | Derived from the instruction and line-section record counts. |
| 12 | 4 | Instruction bytes | Derived. Four bytes per instruction. |
| 16 | 4 | Argument descriptor bytes | Derived. Twelve bytes per descriptor. |
| 20 | 4 | Resource bytes | Derived from the bounds of all referenced text and expressions. |
| 24 | 4 | Source-line bytes | Derived. One four-byte line number per instruction. |
| 28 | 4 | Reserved | Observed. Zero in every sampled script. |

**Derived (481).** The four sections start at byte 32 in the order of
their lengths above. They exactly fill the rest of every sampled file.
An instruction stores the `u8` opcode, the `u8` argument count and a
`u16` extra field. Opcode indexes into YSCM. Instruction arguments consume
descriptors in order. The corresponding `u32` in the fourth section
gives the source-line number.

**Inferred (481).** The command-specific interpretation of the extra word
is incomplete. Published notes associate it with call and return
parameters. The disassembler shows the entire nonzero value.
[YSTB record notes](https://github.com/shimamura-sakura/yuris_decompiler/blob/main/yuris_note.md).

### XOR

**Derived (481).** The four sections each restart the same four-byte
repeating XOR mask at their first byte. The first argument in each
argument-bearing sampled script has resource offset zero before XOR.
The encrypted offset word at byte 8 of that descriptor therefore gives
the key in file order. A recovered key is accepted only when the decoded
instruction argument counts add up to the descriptor count. This
recovered and verified the key for 415 of 418 Erewhon scripts and 331
of 333 Maggot baits scripts.
The three argumentless scripts use the key recovered consistently from
their companion scripts. A core caller can provide the key explicitly.

**Observed (481).** The five distinct bundles contain two keys when read
as little-endian words, `0xdde82464` and `0xb1008f0b`. The v1.02
download and package updates have byte-identical companion tables and
identical disassembly after XOR. Their script keys differ. Neither key
appears as a literal four-byte word in either byte order in the two
installed executables checked.

**Derived (481).** The header version and companion tables alone cannot
select the key. The reader uses the known first offset and validates
decoded opcodes, descriptor counts and resource ranges.
**Inferred (481).** How the compiler chooses the key and how the game
runtime obtains it remain open.

**Derived (500, 555).** The split section boundaries, descriptor lengths
and offset-based XOR recovery also hold for the additional samples.
Multiple bundles at version 555 use different keys. The reader recovers
the key from bytes in the script bundle without a title-specific lookup.

### Arguments

**Derived (481).** Each descriptor contains a `u16` argument ID followed
by a type byte, an assignment byte, a `u32` size and a `u32` offset.
For regular value arguments, size and offset select a byte range in the
resource section. YSCM supplies the argument name where a corresponding
definition exists. The binary reader preserves both tag bytes.

| Descriptor use | Evidence (481) |
| --- | --- |
| WORD, type 0 | Derived. Raw Shift-JIS text. Every byte and record boundary matched the reference text stream. |
| Nonzero type, and type 0 for every command not listed in another row | Derived. The resource slice contains expression tokens. YSCM gives no argument types for these commands. Observed type-0 users are INT, F_INT and F_STR in Erewhon, and S_INT (169) and S_STR (30) declarations in Maggot baits, whose operands decode without raw tokens. A type-0 descriptor of a command not seen yet is read as an expression and must fit the resource section. |
| Type-0 IF, ELSE and LOOP | Derived. A nonzero size word is a destination instruction index. Size 0 means the branch has no destination: 4,841 of 6,752 IF and all 967 ELSE instructions in Erewhon carry one, and no LOOP does. Instruction 0 can never be a destination because every destination follows its branch. The offset word is a resource position. The validated index includes the corresponding LOOPEND for every observed LOOP descriptor. |
| Type-0 RETURNCODE | Observed. The two words occur as metadata rather than a text or expression range. The reader keeps both words and the ID. Their complete semantics remain inferred. |

### Expression tokens

**Derived (481).** A token starts with an opcode byte and a `u16` payload
length. All 4,422,461 sampled tokens in 2,824,998 instruction arguments
fit the shapes below. The decoder keeps the declared byte range, and the
disassembler prints the tokens in stack order.

| Opcode bytes | Payload |
| --- | --- |
| `B`, `W`, `I`, `L` | Signed integers of width one, two, four or eight bytes. |
| `F` | Eight-byte floating-point value. |
| `M` | String bytes framed by matching single or double quotes. Both delimiter forms occur. |
| `H`, `V`, `v` | One reference marker and a `u16` variable slot. These select a scalar, an index base or an array reference. |
| `)` | One zero byte. Ends an array index sequence. |
| `!` `%` `&` `*` `+` `,` `-` `/` `<` `=` `>` `A` `O` `R` `S` `Z` `^` `i` `s` `\|` | Empty payload. Operators, sign change, conversions and index separator. |

**Inferred (481, operator names).** The names follow the published
expression notes. Token shapes alone do not establish evaluation, conversions,
string escapes, reference scope or command-specific descriptor behavior.
The [VM notes](vm.md#expression-evaluation) record the runtime rules and
remaining checks separately. The decoder preserves framed unknown tokens.
A malformed expression is rendered as its raw bytes.
[Expression VM notes](https://github.com/arcusmaximus/VNTranslationTools/blob/main/VNTextPatch.Shared/Scripts/Yuris/Notes.txt).

**Derived (247, 290, 481, 500, 555).** The eight additional sample builds
use the same expression token encoding. All 2,760,172 tokens in
1,844,835 instruction arguments matched the documented token shapes.
The type byte is preserved as stored. Two `S_STR` descriptors in version
290 carry `0x82` and still select ordinary expression slices.

## Companion tables

**Derived (481).** These layouts account for all table bytes except the
explicitly retained extensions. Names and strings are kept as bytes in
core and decoded as Shift-JIS when displayed.

| File and signature | Layout and remaining questions (481) |
| --- | --- |
| `ysc.ybn`, YSCM | `u32` command count and reserved word. Each command has a NUL-terminated name and a `u8` argument count. Each argument has a NUL-terminated name, a type code and a flag byte. Both tag values and the 1,045 trailing bytes are preserved. The per-command type/flag semantics and trailer layout remain inferred. |
| `ysl.ybn`, YSLB | `u32` count and 256 `u32` bucket starts keyed by the high byte of the label hash. Each label has a `u8` name length, the name, `u32` hash, `u32` instruction index, `u16` script ID and two depth bytes. The depth interpretations come from the published notes. The CLI annotates defined labels and branch targets by location and resolves unique literal GO/GOSUB operands by name. |
| `ysv.ybn`, YSVR | `u16` count. Each entry contains a scope byte (1 global, 2 static, 3 folder), extension byte, `u16` script ID and slot, type byte, `u8` dimension count and `u32` dimensions. Type 0 has no initializer, 1 is `i64`, 2 is `f64` and 3 is a `u16` length plus expression bytes. The extension meaning remains unknown. Erewhon and Maggot baits use folder variables across scripts in the same YSTL source directory (3,401 and 976 references). The 555 sprite scripts also use declarations from an ancestor directory in `sprite/cgload`. Directories are compared as exact Shift-JIS bytes. The CLI shows a scope-qualified name for an unambiguous match, naming the declaring script, and the raw slot otherwise. |
| `yse.ybn`, YSER | `u32` count and reserved word, then `u32` IDs paired with NUL-terminated error strings. |
| `yst.ybn`, YSTD | Two `u32` global totals, variables and texts. The complete compiler bookkeeping behind the totals remains inferred. |
| `yscfg.ybn`, YSCF | Five `u32` words for reserved, compilation, width, height and enable settings. Eight image slot bytes, four sound slot bytes, nine `u32` settings words and a `u16` caption length precede the caption. The trailing eight bytes in later bundles are preserved. Sound lookup uses the first two sound slots, with versioned WAV/Ogg mappings; see [sound](sound.md#files-configuration-and-decoding). Other settings and trailer semantics remain inferred. |
| `yst_list.ybn`, YSTL | `u32` count, then script ID, path length and path bytes, `u64` modification time and three `u32` counts for variables, labels and texts. Eight of the 426 slots have no corresponding compiled file. |

**Observed.** A version number does not identify a build of the engine. Erewhon
and Maggot baits are both 481 with 119 commands, and only Erewhon's FILEACT has
WEBP. The 555 executables of 2017 (Neko-nin) differ from those of 2020 and later
(Drapri, SACRIFICE VILLAINS) in many command handlers. The tested titles have 85
commands in 247, 93 in 290, 119 in 481, 99 in 500 and 121 in 555. Running a game
with another count is refused, because its register numbers are not known; its
files can still be listed and disassembled.

**Open (500).** A build with 121 commands has been reported. No sample of it
was available. The [version summary](README.md#differences-across-the-five-script-versions)
describes the sampled command tables, not every build sharing their version.

**Observed (247, 290, 500, 555).** The YSCM command, YSLB label and YSER
message records keep their shapes. Counts, command numbers and argument
names come from the individual tables. The version matrix gives the
optional YSVR byte and YSTL count. The caption length is a `u16` at the
listed offset. Older configuration settings between the dimensions and
caption are retained as raw bytes. Their runtime meaning remains inferred.

Format references for the record fields and expressions.
[VNTranslationTools notes](https://github.com/arcusmaximus/VNTranslationTools/blob/main/VNTextPatch.Shared/Scripts/Yuris/Notes.txt) ([MIT](https://github.com/arcusmaximus/VNTranslationTools/blob/main/LICENSE)),
[yuris_decompiler notes](https://github.com/shimamura-sakura/yuris_decompiler/blob/main/yuris_note.md) ([MIT](https://github.com/shimamura-sakura/yuris_decompiler/blob/main/LICENSE)).
