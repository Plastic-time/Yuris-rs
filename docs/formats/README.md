# YU-RIS format notes

These notes separate evidence about the original engine from the behavior of
this implementation. Engine claims use these tags:

- **Observed**: seen directly in game files or in the original engine.
- **Derived**: follows from observed facts.
- **Inferred**: a hypothesis that still needs checking.

A claim states the versions or builds checked. **Open** identifies a question
that the evidence does not settle. **Host policy** and **Host implementation**
describe our choices or API, rather than original-engine behavior. **Checked**
reports a comparison whose reference and scope are given in that section.

Version numbers refer to `YSTB` unless a page explicitly names another format,
such as the archive version in [YPF](ypf.md). A matching version number does not
establish matching command tables, behavior or executable addresses.

| Notes | Contents |
| --- | --- |
| [YPF](ypf.md) | Archive indexes, name masks, checksums and payloads |
| [YBN](ybn.md) | Script sections, expression tokens and companion tables |
| [Text VM](vm.md) | Execution, variables, numeric rules, tasks and input |
| [Graphics](graphics.md) | Image codecs, layers, fonts, effects and presentation |
| [MATH3D](math3d.md) | Native projection operands and calculation |
| [Sound](sound.md) | Commands, queues, decoding, clocks and output |
| [YMV](ymv.md) | Frame-selected JPEG animations |
| [Movie](movie.md) | MPEG/ASF decoding and timed movie playback |

## Differences across the five script versions

**Observed and derived.** This table summarizes the sampled builds. Each row
links to the detailed evidence and its limits. It is not a complete version
specification. In particular, arithmetic precision and expression semantics
are separate properties.

| Feature | 247 | 290 | 481 | 500 | 555 |
| --- | --- | --- | --- | --- | --- |
| [YSTB layout](ybn.md) | Interleaved | Interleaved | Split | Split | Split |
| [YSVR extension / YSTL text count](ybn.md) | Absent / absent | Absent / absent | Present / present | Absent / absent | Present / present |
| [Sampled YSCM command count](ybn.md#companion-tables) | 85 | 93 | 119 | 99 | 121 |
| [Main-thread x87 precision](vm.md#default-version-500-precision) | 53 bits | 53 bits | 53 bits | 24 bits with the default D3D renderer | 53 bits in the sampled configurations |
| [Floating expression `/0`; `%`](vm.md#default-version-500-precision) | 0; left operand | Not established here | 0; left operand | 0; left operand | 0; left operand |
| [Font banks](graphics.md#text-and-windows-font-selection) | One | One | Eight | Eight | Eight |
| [SOUND PAUSE / SOUNDINFO CODEC](sound.md#command-tables-and-native-entries) | Absent / absent | Present / absent | Present / present | Present / absent | Present / present |
| [PCM ring duration](sound.md#software-output-and-native-buffer-controls) | Two seconds | Two seconds | One second | Two seconds | One second |
| [YMV source ownership](ymv.md#native-command-behavior) | No commands | No commands | Per CG image | Global | Per CG image |

The floating-expression row covers those two operators in the checked
expression modes. It does not generalize to compound assignments, conversions
or array indices. The 290 rules remain open. The 500 build with 121 commands
also remains outside the sampled runtime coverage.

Build differences matter within one version. The 481 FILEACT tables differ
between Erewhon and Maggot Baits. The 555 builds differ in
[font effects](graphics.md#text-and-windows-font-selection),
[registered resources](vm.md#registered-resources-within-version-555) and
[sound queue completion](sound.md#queue-completion-within-555).

## Executables behind the addresses

Addresses such as `0x43e4e4` identify one particular executable. Unless a
page or a nearby title says otherwise, the address defaults are Four-leaf
for 247, Eroge for 290, Erewhon for 481, euphoria disc for 500 and Drapri for
555. The following hashes identify those builds and the named alternatives:

| Title | YSTB | File | Bytes | SHA-256 |
| --- | ---: | --- | ---: | --- |
| Four-leaf | 247 | `Four-leaf.exe` | 610304 | 07f87c19c1de1ee72ee640f56b9c74c3597bf351dd696357bcddaa1548229a0f |
| えろげー！～Hもゲームも開発三昧～ | 290 | `eroge~.exe` | 1083392 | f2fadf35c058158c09d11ffba97b554269e9f306716bcfb0426663d3cc873b73 |
| euphoria | 500 | `euphoria.exe` | 2012160 | d5c7579a122a9f0e22dd8cc8897ef892972026516dc78fb3c8f0f4838b1d3ed8 |
| euphoria, 1.02 update | 500 | `euphoria.exe` | 2012672 | d30b992fc56a9e7ae8c3235664e929cd47eeaaa12ad74f8ddf8b7e15dec3184d |
| Erewhon | 481 | `erewhon.exe` | 2224640 | a2e27ed71683b760ef203b4683ec6e2e99d3d99cf5700694913ed57ebbc63aaf |
| Maggot baits | 481 | `maggotbaits.exe` | 3628032 | 4c4f99dfd6cef0f999b8e66a941ed288c96670ade4be47ddd1a08c5979e7bf56 |
| フラテルニテ HDリマスター | 481 | `fraternite_hd.exe` | 3630080 | a9171c872919844fac3c0fa91d9e581ca43dba17f9f5271d64a9c7e57822a4c7 |
| 猫忍えくすはーと | 555 | `nekonin.exe` | 3522560 | 5cced8288909ac9f6d276346e2139ca806cc95704eb1e50c458b34cb5fab79d5 |
| 猫忍えくすはーと, Steam edition | 555 | `nekonin.exe` | 2116608 | bda6e9ba11a9b2da420842ec9148a84746d163d32df123f07113921d591a059f |
| 竜姫ぐーたらいふ | 555 | `drapri.exe` | 2114048 | a5661c0ba64c49172c3a5b576c259b32fe4fa9a046cbf6eb390a0f232c63d3d7 |
| SACRIFICE VILLAINS | 555 | `sacrifice_villains.exe` | 3520000 | 11ac690546c292818a1bcc6ce21e1c56deb44b475123d390bb7042cb6d18b916 |

An address for 猫忍えくすはーと refers to the disc edition unless the text names the
Steam one.

An euphoria address uses the disc build unless it is marked **1.02**. Paired
addresses explicitly state their order. Instruction for instruction, 99.5% of
the disc build's engine code also occurs in the update, but many addresses
differ. A valid instruction boundary in both files does not establish that the
instructions have the same role.
