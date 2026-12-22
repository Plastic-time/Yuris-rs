# Coverage table

Handling was read at source commit `38f16c740ccf1d5c2f1c4d20fc1357e1667fb31c`. Static counts reuse the nine-sample disassembly archived at `1d718f6ba27270862edba04fcdfcff62b448c8b2`. This update does not rerun the corpus or the original games. `yuris play`, `yuris run` and `yuris render` have different host behavior.

Handling and native evidence are independent. `READ` records an implementation path, not correctness. Own-output frame hashes, text replays, decoder-library references and synthetic host tests do not establish a native comparison. Static counts include scripts and declarations a playthrough may never reach. No overall completion percentage is reported.

| Status | Meaning in `yuris play` |
|---|---|
| READ | Reads the operand or executes the command; correctness is separate. |
| PART | Implemented with the stated branch or domain limit. |
| FIXED | Returns a constant or empty state. |
| SKIP | The host omits the effect and records a diagnostic. |
| DROP | Omits the effect without a diagnostic. |
| STOP | Stops with an unsupported-command error if executed. |
| NOOP | Confirmed empty release handler; no unsupported-command count. |

| Native evidence | What the entry establishes |
|---|---|
| Not inspected | No scoped evidence entry has been audited into this ledger. It does not assert that nobody has ever read the command. |
| Disassembly only | A native instruction or data path was inspected. Partial Unicorn slices and hardware instruction-sequence checks remain explicitly scoped here. |
| Function comparison | Selected original functions or workers were executed on bounded inputs and compared. Replaced callees, devices, writers and unmodeled branches remain outside the claim. |
| Original output comparison | A paired original-game picture or audio capture at a verified point. No command or operand is assigned this tier here. |

A command entry describes only its linked scope. An operand has its own entry and never inherits a command-level comparison. Neither tier proves full command, scene, sound-device or playthrough equivalence. Native tiers inventory the existing linked evidence; those probes were not rerun for this ledger update. The Docs column is only a text-search navigation hint.

The operand audit reduced 47 broad family-level comparison entries to their documented static evidence pending individual execution receipts. Their implementation status is recorded separately.

## Remaining player-visible work

Read at source commit `38f16c740ccf1d5c2f1c4d20fc1357e1667fb31c`. This is a gap ledger, not a fresh play test. Graphics, projection, sound, movies, YMV, font effects and desktop input now have implementation paths. The former M3-only list does not describe this source.

The save/load rows additionally describe typed groups at `9953b637546e70463a8cda8b3351bd11b42c9165`.
The FILEACT image-export descriptions were additionally read at `1aec371ed71ff8e02167399082a58b762fbfc0e3`.
The PRODUCT tokenizer descriptions were additionally read at `3431b248320dc36ea6be8775831044c202462d9f`.
The other gap rows and static corpus counts retain their stated audit scope.

| Area | Current gap | Native evidence | M |
|---|---|---|---|
| Saves and loads | Ordinary variable FILE saves and 481/555 memory banks and typed groups use host storage; desktop mode 0 has a natural root in 481/555. Windows modes 1..3 resolve paths from an explicitly selected, recognized PE identity. Graphical hosts also implement their CPU bitmap records. Older/GPU/YMV images, other legacy paths, unselected engine identities, configuration flows and complete game recovery remain open. Kind2 FILE/MEM LOAD accepts parsed G flags within the documented scope. | Bidirectional ordinary, typed-group and CPU bitmap FILE/MEM comparisons execute original handlers, codecs, file I/O and apply with resolved parser/descriptor fixtures; bitmap comparisons cover fixed 481/555 builds; complete game recovery remains open | M5 |
| Menus and configuration | 247, 290 and 555 run MENU, MENUINFO and MENUEND in the VM, and desktop play binds WINDOW MENUID bars; 555 also queues MENUACT. 481/500 menus, the 290 MENUACT, TRAY menus, configuration UI and exclusive display-mode switching are not exposed. | Disassembly only for selected window branches; complete menu/configuration flow open | M5 |
| File and registered resources | FILEACT performs CREATE, COPY and DELETE inside the save store in 290/481/555. Cache requests complete without registering resources. ID/numbered CPU bitmaps export as BMP, PNG, JPG or always-lossless WebP; groups, textures and YMV sources remain unsupported. In Windows desktop play, EXEC opens web pages, including those given to Internet Explorer, and folders inside the game or save folder. Other file/shell branches retain their earlier audit limits. | [Bounded image-writer function comparisons](#fileact-image-writer-scope); node selection, full export flow and the real shell call remain unpaired | M5 |
| Extended timers | SYSTEM TIMECOUNT2/3/4 and reads of @1[2..4] retain a warning and zero/ignored behavior. | Not inspected (complete four-timer contract) | M5 |
| Text and private commands | PRODUCT COM=22 follows the Drapri 555 tokenizer; other builds' tokenizers have not been compared. Legacy native text binding, invalid controls and unobserved private COM paths remain limited. | [Drapri tokenizer](formats/vm.md#scenario-tokenizer) by disassembly; its scenario text counts match the original's saved read-flag records. Selected 555 TEXT-handler comparison; other builds open | M2/M3 |
| Numerical and rendering fidelity | MATH uses hardware x87 on x86; the portable POW fallback is approximate. CRT exception paths, extreme MATH3D last bits, cross-job packed-register state, GPU edges and the full rotated texture chain remain open. | Bounded function comparisons and static/hardware instruction evidence; no universal pixel/numeric equivalence | M3 |
| Sound and movie fidelity | Live/native scheduling, first device cursor, failure paths, decoder packet reads and several backend boundaries remain open. Offline policies and system decoder references have their own scopes. | Selected original handler/worker functions; no paired end-to-end original audio timeline recorded here | M4 |
| Full game flow | Paired original checkpoints, all routes, endings, menus, saves, transitions and audiovisual output remain unverified as a whole. | No full-playthrough equivalence claim | M6 |

## Verification dimensions

| Dimension | Recorded scope | Result for complete equivalence |
|---|---|---|
| Functions | Selected bounded original functions/workers; some callees or devices replaced; static-only rows remain visible below. | incomplete |
| States | Eight selected scalars match at one source WAIT site. A 65,536-cell global matrix has three differences. Configuration inputs and runtime phase remain unpaired. | incomplete |
| Pictures | One settled Drapri title source canvas matches the observed host output pixel for pixel. Bounded worker tests and own-output regressions have separate scopes. Native presentation order and GPU behavior remain open. | incomplete |
| Sound | Selected state/call records, decoder and offline mixer checks; no complete paired original-device timeline in this ledger. | incomplete |
| Playthrough | No claim that every route, ending, save/menu operation and output matches an original build. | incomplete |

## Function comparison scopes

These scopes inventory execution receipts. They were not rerun for this
ledger. Except for the source bindings stated within a scope, historical
comparator binaries have not been bound to the current source commit.
Their results do not certify the complete current player.
Build names below refer to the [executable pin table](formats/README.md#executables-behind-the-addresses).

### CG function scope

`plain-alpha-after-2500.json` and `tid-all-2500-final.json` each contain
760 row records, 2,500 cases per record: 1,900,000 cases per receipt.
Both record zero differing cases and pixels against the historical Rust
comparator. Builds are Four-leaf, eroge, Erewhon, Maggot baits,
Fraternite HD, euphoria disc, euphoria 1.02, Neko-nin disc, Drapri and
Sacrifice Villains. Neko Steam is not included.

Each build covers MODE 0..18, marked 0/1 and full-opacity 0/1.
Widths are 1..9, 33 and 100; alignment is 0..3. Opacities are
1, 2, 64, 127, 128, 129, 173, 200, 254, 255 and 256.
TID uses fixed boundary pairs and sampled T=1..255, TA=-256..256.
The probes execute initialized native row functions over synthetic,
guarded buffers. They restore CPU context between cases. Resource
loading, CG dispatch/name binding, cross-job packed-register state,
GPU work and whole-frame ordering are outside this comparison.
Native initialization and synthetic memory setup are part of the
historical harness; its complete callee/source attestation remains open.
See the [software-row notes](formats/graphics.md#software-fades-and-masks).

### TEXT function scope

`text-probe.json` records 152 cases for each of three 555 handlers:
Drapri, Neko-nin disc and Neko Steam. It compares the native builds
with each other, not native output with Rust. The two Neko builds agree;
32 cases differ across the three builds.

Inputs include all 16 combinations of four boolean config flags, eight
specified resource-probe result vectors, six short line-ending variants,
capacity 0/1/8, and selected reader returns -1/-2. The recorded outputs
are handler return, diagnostic trace, resource trace and writer calls.
The parser, normalization, resource probes/readers, variable writer,
allocation/free, copy and formatter paths use stand-ins. Writer calls
do not execute real array writes. This establishes bounded dispatch and
line splitting, not the real parser, resources, array bounds or full
text-consumer chain. See the [555 resource notes](formats/vm.md#registered-resources-within-version-555).

### SOUND function scope

The historical `orig.py`/`fuzz.py` probes execute SOUND and SOUNDEND
handlers, queue consumption, fade, natural-end and refill functions.
`qfuzz.py` also calls SOUNDINFO. The five builds are Four-leaf (247),
eroge (290), Erewhon (481), euphoria disc (500) and Drapri (555).
Their cached PE raw sections were compared with those pinned files.

The synthetic file set has four PCM fixtures: 8,000 Hz mono 8-bit
(12,000 and 700 sample frames), 22,050 Hz stereo 16-bit (30,001 sample
frames), and 11,025 Hz mono 16-bit (5,000 sample frames). Sequences select node/group names,
file changes and missing files, play/end/pause, volume 0..256,
pan/pitch 0..512, loop 0..3 and bounded start/restart/end/fade values.
Selected time increments are 1, 3, 7, 20, 21, 40, 100, 333, 999 and
1,500 ms. These are sampled sequences, not their Cartesian product.

Parameter descriptors are synthesized. Allocation/free, diagnostics,
resource loading, decoder leaves, CRT memory operations, WinMM I/O,
clock/sleep, critical sections and DirectSound/device cursors use
stand-ins. SOUNDINFO's output writers record values rather than
executing the native variable setter. Compared fields include node
state, pause, loop count, positions, ranges, volume/fade and metadata;
the harness skips selected fields and unmodeled/error paths.

`oracle_final.log` records 167,148 selected query-field comparisons
without a reported mismatch, subject to its skips and TIME exemption
for stopped or invalid-position cases. The same log retains position
differences in 481/500/555 sequence tests. It is not an all-fields pass.

Separately, `queue-probe.json` records nine 555 consumer cases:
operation return -1/0/1 in Drapri, Neko-nin disc and Neko Steam.
It checks ACK/index writes with the operation leaf replaced. It does
not execute codecs/devices or establish each SOUND operand separately.
See [queue completion](formats/sound.md#queue-completion-within-555).

### FILEACT image-writer scope

The implementation exports untransformed CPU bitmaps selected by ID or a
numbered child (290 also accepts NO without ID). Groups, textures and YMV
sources are unsupported. WebP always uses lossless encoding, including
SET 0..100 requests that the original encodes lossily. These are host
implementation limits, separate from the comparisons below.

For fixed Drapri (555), `original-host-comparison.json` records three BMP
cases: 1x2, 3x2 and 4x2. Decoded pixels match; the pixel-array-size header
field differs. Its six 3x2 PNG cases cover zero/nonzero alpha flags and
compression 0/5/9. Decoded RGBA and the post-call source cells match;
compressed streams differ. `formats-result.json` and `native-report.json`
record the original PNG writer and its pinned YSPNG ordinal 3, including
the opaque source's alpha mutation. These BMP/PNG receipts use the frozen
host probe at `107b9cfb496985e0ea45fb5a94c01170b0cf07d2`.

`jpeg20-summary.json` records 20 byte-identical original JPEG outputs,
including the retained 650-byte Drapri 3x2 quality-90 reference. Drapri
covers seven quality-90 size/noise cases through 640x480, a 32x32 gradient
at qualities 1/49/50/75/100, and black, white and red/blue checker inputs.
The other cases are an asymmetric eroge (290) bitmap and the same 3x2
input in Erewhon (481), euphoria 1.02 (500) and Neko-nin disc (555).
The eroge comparison uses the recorded bottom-up-row control. The Rust
probe compiles the production JPEG encoder and its three unchanged
helpers from `14aa8e68dd25758b4b7a4fee462c26d2fd9379dd`; those source files
are unchanged at `1aec371ed71ff8e02167399082a58b762fbfc0e3`.

These calls use CRT-initialized writers and synthetic bitmap objects,
without WinMain or a game loop. They do not execute the native FILEACT
parser, ID/NO lookup, paths or complete desktop export flow. Other BMP/PNG
builds and dimensions, JPEG builds and inputs outside the listed cases,
and native WebP outputs have not been compared in these receipts. See
[the implementation and writer rules](formats/vm.md#file-actions).

## Local follow-up evidence after the source commit

These local audits are not merged into the source counted above. They add no original-game output tier.

| Audit | Source | Native scope | State checkpoints | Original picture/audio | Result |
|---|---|---|---|---|---|
| Text boundaries and 555 labels | `d33a1b5ea3df196fd52eae0381196445eb008e6f` | Static producer/consumer/label paths, bounded slices and a complete 247 literal formatter. Length excludes NUL; a final CP932 lead byte copies that terminator. Other full formatter chains remain open. | No original game started for this audit | None from this audit | incomplete |
| Stop-point observer | `64d6c52d5ca51e00f1cf18526bf1dca8579d62fb` plus private observer | Eight selected scalars agree at the same source WAIT site. A complete 65,536-cell global matrix has 65,533 equal cells and three differences. | Configuration inputs, visit, task phase and clock remain unpaired. No complete paired dialogue state or planned 200-stop comparison. | One settled 1920x1080 title source-canvas RGB match; not post-GDI presentation | incomplete |
| Configuration input control | `64d6c52d5ca51e00f1cf18526bf1dca8579d62fb` plus private observer | Temporarily removing the owned copy configuration changes four matrix cells relative to the prior native capture. The startup count then matches the host; three window/timer cells still differ. The original input was restored and hash-checked. | Different runs and configuration snapshots; no same-tick replay or numeric-bug attribution | None | incomplete |
| CGACT draw sources | `64d6c52d5ca51e00f1cf18526bf1dca8579d62fb` plus private observer | At twelve consecutive text draws after a common anchor, native and host bytes before the terminating NUL match. The host observer records every actual text draw in that interval without filtering by script or site. | Draw-source inputs, not twelve complete dialogue states or rendered text comparisons | None | incomplete |
| Clock and DirectSound observer | `38f16c740ccf1d5c2f1c4d20fc1357e1667fb31c` plus private observer | Version-two records include completed GetCurrentPosition results and both outputs, TID and object generation. A 1,200-loop pilot also records 7,209 real timeGetTime returns without substituting the clock. | Committed logger prefixes use the last safe observer boundary. They are not a complete list of API returns up to the pause. Clock/cursor freezing and full hook identity remain open. | Five repeated settled title sources match the earlier DirectSound-observer baseline; no paired audio timeline | incomplete |
| Numerical rules and precision split | `bd6b4b346d545d185c7a3d4a93b2dda859dbf1e1` | Measured numerical domain: pass. Coordinate FILD/divide/store instruction host and independent direct x87 checks. The 28,230 default-profile results compare old and new implementations, not the original engine. | No paired original-game checkpoints | None | incomplete |
| Queued Play failure | `1f1c47e30bbba77321a5cd9981470ddb1f56efe1` | Three muted Neko Steam process probes force E_FAIL. The worker exits with an unacknowledged item and still-owned critical section; diagnostic UI is replaced by IDOK. A Drapri control advances three outer loops. | Bounded queue/ACK/thread-exit snapshots, not ordinary gameplay | No native audio-output or full-picture equivalence claim | incomplete |
| MATH typed destinations | Hardware host and typed storage | The x86 host retains the wide result through FISTP integer conversion. The software fallback still narrows to binary64. Matching FLT output does not establish INT equality. | Synthetic complete Program regressions; no original-game checkpoint | None | bounded x86 pass; portable precision incomplete |
| Floating constant consumers | `38f16c740ccf1d5c2f1c4d20fc1357e1667fb31c` | Widths, bits and bounded consumer uses match for 144 address/width pairs at 234 read sites. Three shader items remain partial and 1,540 entries remain open. This is a static subset, not a complete floating-point behavior comparison. | No original-game checkpoint | None | incomplete |
| Modern Task parameters | `eeed4b8a382a5f09308e7cf5cc3e9a96dfd54643` | Bounded direct one-dimensional Task reads use slots 67/68/69 and the observed final consumer projection. Compound Task expressions and numeric Task-string consumers are explicitly unsupported. Other unclosed forms remain open. | Synthetic storage and Program/CLI comparisons; complete owner lifetime remains open | None | incomplete |
| Four timers | `36fdb047b93fbf6e80b0de2d31b684d7dc5e13da` | Bounded native getter/state comparisons use fixed ticks. Restore flow, device time and the complete original runtime remain open. | Fixed-tick function cases, not paired original-game checkpoints | None | incomplete |
| Save/load pre-read | `38f16c740ccf1d5c2f1c4d20fc1357e1667fb31c` | Selected compression fields and FILE-to-whole-INT apply, cleanup and error paths were read statically. | No host-produced save read-back, complete recovery flow or M5 implementation | None | incomplete |
| Variable FILE/MEM saves | `92041577c22db5f42779d1a1b11aa0eb3cebf1cb` | Original fixed-555 handlers, codecs, CRT I/O and typed apply read host saves and produce files the host reads. Resolved argument and descriptor fixtures replace parser/startup state. Typed scalar/array payloads, memory bundles, retained inactive buffers and file sentinels have bounded comparisons. | Function-level restored values; complete save/load/continue flow remains open | None | incomplete |
| Typed variable groups | `9953b637546e70463a8cda8b3351bd11b42c9165` | A frozen CLI reads native FILE/MEM groups and emits newly encoded groups the fixed Drapri handlers read. All twelve class/type selections, complete arrays and raw integer/float/string cells use synthetic resolved arguments and descriptors. The 481 key routes have separate static readings. | Bounded restored values; original full-frame scheduling and save/load/continue remain open | None | incomplete |

The title and single-input audits retain observed CLI artifact hashes, but their historical build logs do not seal those binaries to a complete source manifest. Full build provenance remains open. A matching source canvas or command input does not promote individual command rows to the original-output tier.
The WAIT matrix observer seals its CLI to tracked source and the script archive. Complete compiler/environment attestation and matching runtime phase remain open.

## Static corpus totals

- Commands: 127 declared, 77 used, 50 declared but unused.
- Command/operand pairs: 1222 declared, 462 used, excluding unnamed operands.
- Instructions: 1,077,570. These are site counts, not runtime coverage.

| Sample | YSTB | Instructions | Used commands |
|---|---:|---:|---:|
| four-leaf | 247 | 21474 | 60 |
| eroge | 290 | 143065 | 65 |
| euphoria | 500 | 166333 | 68 |
| erewhon | 481 | 183590 | 72 |
| maggot | 481 | 132987 | 72 |
| fraternite | 481 | 128877 | 72 |
| neko-nin | 555 | 102342 | 70 |
| drapri | 555 | 81105 | 70 |
| sacrifice | 555 | 117797 | 72 |

## Commands

The default handling applies unless an operand override is listed below. A row may contain both implemented and omitted operations. Counts are independent of handling and evidence.

| Command | M | Samples | Instructions | Default | Where or limit | Native evidence | Docs |
|---|---|---:|---:|---|---|---|---|
| `CG` | M3 | 9 | 10758 | READ | run/render/graphics.rs change(); bitmap/texture paths implemented; GPU edges and full matrix chain remain open | Function comparison: [historical bounded software-row comparisons in ten builds; input domain and comparator limits below](#cg-function-scope) | graphics.md:23 |
| `CGACT` | M3 | 9 | 4184 | READ | run/render/graphics.rs act(); native selector order; unsupported resize variants retain diagnostics | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:101 |
| `CGEND` | M3 | 9 | 2736 | READ | vm/layer.rs and run/render/graphics.rs | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:387 |
| `CGINFO` | M3 | 9 | 1341 | READ | vm/layer.rs and live/graphics host; includes COLOR and hit queries | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:39 |
| `CLIPACT` | M5 | 7 | 8 | STOP | no handler | Not inspected (no scoped entry in this ledger) | none |
| `DEBUGLIST` | M3 | 2 | 47 | NOOP | vm.rs; empty native release handler, no stub count | Disassembly only: [release no-op and selected diagnostic flags/consumers](formats/vm.md#native-stubs) | vm.md:596 |
| `DIALOG` | M3 | 9 | 185 | READ | run/play.rs; confirmation and INPUT; cancellation text for INPUT remains unestablished | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:379 |
| `ELSE` | M2 | 9 | 14047 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | ybn.md:32 |
| `END` | M2 | 9 | 3772 | READ | vm.rs; RESTART=0 ends, other values are unsupported | Not inspected (no scoped entry in this ledger) | movie.md:178 |
| `ERROR` | M3 | 9 | 9 | PART | vm.rs stores COM flags; COM_CG has a confirmed consumer; other diagnostic consumers remain open | Disassembly only: [release no-op and selected diagnostic flags/consumers](formats/vm.md#native-stubs) | graphics.md:90 |
| `FILEACT` | M5 | 9 | 299 | PART | vm/file_action.rs, run/save.rs and run/shell.rs; 290/481/555 CREATE, COPY and DELETE inside the save store; ID/numbered untransformed CPU bitmaps export through host image_export.rs as BMP/PNG/JPG/always-lossless WebP; groups, textures and YMV sources remain unsupported; Windows desktop EXEC opens web pages, Internet Explorer pages and folders inside the game or save folder; cache requests complete without effect; other file/shell branches retain their earlier audit limits | Function comparison: [bounded BMP/PNG/JPEG writers only](#fileact-image-writer-scope); other branches [disassembly only](formats/vm.md#file-actions) | vm.md:923,1045 |
| `FILEINFO` | M2 | 9 | 199 | READ | vm.rs; file existence/size queries; RELATION still receives 0 | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `FLASH` | M4 | 8 | 8 | STOP | no handler | Not inspected (no scoped entry in this ledger) | none |
| `FLASHEND` | M4 | 8 | 8 | STOP | no handler | Not inspected (no scoped entry in this ledger) | none |
| `FLASHINFO` | M4 | 8 | 8 | STOP | no handler | Not inspected (no scoped entry in this ledger) | none |
| `FLT` | M2 | 9 | 1503 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | math3d.md:19 |
| `FONT` | M3 | 9 | 639 | READ | run/text_font.rs and run/render/graphics.rs; Windows GDI glyph path; other platforms have reduced effects | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:101 |
| `FONTINFO` | M3 | 9 | 70 | READ | run/text_font.rs and run/render/graphics.rs; Windows GDI glyph path; other platforms have reduced effects | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:109 |
| `FPS` | M3 | 9 | 18 | READ | run/play.rs; live fixed-point pacing and skip gates; virtual replay does not pace | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:379 |
| `F_FLT` | M2 | 2 | 263 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | none |
| `F_INT` | M2 | 6 | 2193 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | ybn.md:109 |
| `F_STR` | M2 | 6 | 321 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | ybn.md:109 |
| `GO` | M2 | 9 | 7285 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:31 |
| `GOSUB` | M2 | 9 | 354570 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:48 |
| `G_INT` | M2 | 1 | 91 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | none |
| `G_STR` | M2 | 1 | 25 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | none |
| `IF` | M2 | 9 | 57595 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | vm.md:39 |
| `IFBLEND` | M2 | 9 | 14047 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | vm.md:497 |
| `IFBREAK` | M2 | 9 | 64 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | none |
| `IFCONTINUE` | M2 | 3 | 7 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | none |
| `IFEND` | M2 | 9 | 57595 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | vm.md:39 |
| `INPUT` | M3 | 9 | 17 | READ | run/play.rs; keyboard, mouse and WinMM pad input | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:372 |
| `INT` | M2 | 9 | 17376 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | math3d.md:19 |
| `LABELINFO` | M2 | 9 | 9 | READ | vm.rs; supported EXIST query | Not inspected (no scoped entry in this ledger) | none |
| `LET` | M2 | 9 | 122888 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | graphics.md:366 |
| `LOAD` | M5 | 9 | 3189 | READ | vm/save.rs with explicit storage; ordinary variable FILE/MEM records, memory-bank bundles, 481/555 typed groups and graphical CPU bitmaps; kind2 LOAD group flags are supported; other configuration flows remain open | Function comparison: [bounded fixed-555 variable apply and FILE/MEM read-back](formats/save.md); complete recovery open | save.md |
| `LOOP` | M2 | 9 | 6165 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | sound.md:25 |
| `LOOPBREAK` | M2 | 9 | 2086 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | none |
| `LOOPCONTINUE` | M2 | 9 | 642 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | vm.md:503 |
| `LOOPEND` | M2 | 9 | 6165 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Not inspected (no scoped entry in this ledger) | vm.md:256 |
| `MATH` | M2 | 9 | 228 | READ | vm/native.rs and vm/random.rs; live seed comes from host time; POW is approximate outside its documented exact domain | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:312 |
| `MATH3D` | M3 | 6 | 6 | READ | vm/math3d.rs; x87 CRT last bits near extreme exponents remain unverified | Disassembly only: [481/555 command and calculator; extreme CRT last bits open](formats/math3d.md#original-handlers) | math3d.md:1 |
| `MENU` | M5 | 9 | 167 | PART | vm/menu.rs for 247, 290 and 555; 481 and 500 keep the run.rs stub | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENUINFO` | M5 | 9 | 9 | PART | vm/menu.rs for 247, 290 and 555; 481 and 500 keep the run.rs answer 0 | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MOUSE` | M3 | 9 | 34 | READ | run/play.rs mouse(); includes custom-cursor ID and hotspot HX/HY | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:303 |
| `MOVIE` | M4 | 9 | 138 | READ | vm/movie.rs and run/movie; versioned state, metadata, Windows playback and offline decode; see movie.md | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:170 |
| `MOVIEEND` | M4 | 9 | 31 | READ | vm/movie.rs and run/movie; versioned state, metadata, Windows playback and offline decode; see movie.md | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:170 |
| `MOVIEINFO` | M4 | 9 | 50 | READ | vm/movie.rs and run/movie; versioned state, metadata, Windows playback and offline decode; see movie.md | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:15 |
| `PRODUCT` | M2 | 7 | 116 | PART | vm/file_text.rs and run/product.rs; private COM values may return neutral answers; COM=22 follows the Drapri 555 tokenizer | Disassembly only: [selected COM/resource registration branches; remaining branches open](formats/vm.md#product-commands-and-external-text) | graphics.md:339 |
| `RETURN` | M2 | 9 | 21048 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | graphics.md:181 |
| `RETURNCODE` | M3 | 7 | 156215 | READ | vm.rs and native text producer; descriptor-only fallback is ignored without a native text buffer | Disassembly only: [producer/consumer instructions; local boundary slices are not complete command calls](formats/graphics.md#native-text-output) | graphics.md:149 |
| `SAVE` | M5 | 9 | 2055 | READ | vm/save.rs with explicit storage; ordinary variable stage/FILE, 481/555 MEM/typed groups and graphical CPU bitmap records; other image owners remain open | Function comparison: [bounded fixed-555 variable snapshots and FILE/MEM read-back](formats/save.md); complete recovery open | save.md |
| `SAVEEND` | M5 | 9 | 51 | READ | vm/save.rs clears staged records and preserves memory banks | Function comparison: [fixed-555 stage/bank lifetime controls](formats/save.md) | save.md |
| `SOUND` | M4 | 9 | 596 | READ | vm/sound and run/sound; versioned state, live output and offline mixing; native scheduling/device failures remain open | Function comparison: [historical five-build handler/worker/query comparisons and separate 555 queue probes; domain and stand-ins below](#sound-function-scope) | movie.md:251 |
| `SOUNDEND` | M4 | 9 | 46 | READ | vm/sound and run/sound; versioned state, live output and offline mixing; native scheduling/device failures remain open | Function comparison: [historical five-build handler/worker/query comparisons and separate 555 queue probes; domain and stand-ins below](#sound-function-scope) | sound.md:15 |
| `SOUNDINFO` | M4 | 9 | 164 | READ | vm/sound and run/sound; versioned state, live output and offline mixing; native scheduling/device failures remain open | Function comparison: [historical five-build handler/worker/query comparisons and separate 555 queue probes; domain and stand-ins below](#sound-function-scope) | sound.md:15 |
| `STR` | M2 | 9 | 4488 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:39 |
| `SYSTEM` | M3 | 8 | 54 | READ | run/play.rs; extended timers are not implemented | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:3 |
| `SYSTEMINFO` | M2 | 4 | 27 | READ | vm.rs; SCRIPTNUM, SCRIPTFILE and TEXTNUM use the script index; other queries use host answers | Not inspected (no scoped entry in this ledger) | vm.md:91 |
| `S_FLT` | M2 | 9 | 564 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | none |
| `S_INT` | M2 | 9 | 9770 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | ybn.md:109 |
| `S_STR` | M2 | 9 | 1748 | STOP | no execution arm; YSVR declarations still supply initial storage | Not inspected (no scoped entry in this ledger) | ybn.md:109 |
| `TASK` | M2 | 9 | 76 | READ | vm.rs, vm/tasks.rs, vm/saved_tasks.rs and vm/position.rs; SCRIPTPOS is implemented | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASKEND` | M2 | 9 | 20 | READ | vm.rs, vm/tasks.rs, vm/saved_tasks.rs and vm/position.rs; SCRIPTPOS is implemented | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASKINFO` | M2 | 9 | 154 | READ | vm.rs, vm/tasks.rs, vm/saved_tasks.rs and vm/position.rs; SCRIPTPOS is implemented | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | sound.md:751 |
| `TEXT` | M3 | 9 | 20 | READ | vm/native_text.rs and run/render/text_window.rs; FILE/LET uses the 555 external-text path | Function comparison: [152 cross-build handler cases with parser/resource/CRT/writer stand-ins; not a Rust comparison](#text-function-scope) | graphics.md:101 |
| `TRAY` | M5 | 8 | 16 | STOP | no handler | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | M2 | 9 | 2249 | READ | vm/native.rs; includes STRFIRST and NO2 | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:302 |
| `VARINFO` | M2 | 9 | 897 | READ | vm/native.rs; includes STRFIRST and NO2 | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:302 |
| `WAIT` | M3 | 9 | 2459 | READ | vm.rs and vm/realtime.rs; virtual replay and live clocks differ | Not inspected (no scoped entry in this ledger) | graphics.md:149 |
| `WINDOW` | M3 | 9 | 325 | READ | run/play.rs; nonempty native menu trees and exclusive display-mode switching remain open | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:3 |
| `WINDOWINFO` | M3 | 9 | 282 | READ | run/play.rs window_info(); live window queries | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:270 |
| `WORD` | M2 | 7 | 168234 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [producer/consumer instructions; local boundary slices are not complete command calls](formats/graphics.md#native-text-output) | graphics.md:149 |
| `YMV` | M4 | 7 | 25 | READ | vm/ymv.rs, run/ymv.rs and host/ymv.rs; versioned state and JPEG-frame decode | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | vm.md:416 |
| `YMVEND` | M4 | 7 | 10 | READ | vm/ymv.rs, run/ymv.rs and host/ymv.rs; versioned state and JPEG-frame decode | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | vm.md:596 |
| `YMVINFO` | M4 | 7 | 28 | READ | vm/ymv.rs, run/ymv.rs and host/ymv.rs; versioned state and JPEG-frame decode | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | vm.md:596 |
| `_` | M2 | 6 | 12738 | READ | core vm.rs and vm/control.rs; expression precision limits are in vm.md | Disassembly only: [producer/consumer instructions; local boundary slices are not complete command calls](formats/graphics.md#native-text-output) | graphics.md:29 |

## Used operands

Each row has a separate native-evidence entry. Missing entries are work to audit, even when the implementation reads the operand. An operation can intentionally ignore another field because of version or selector precedence; this table does not infer execution from mere presence.

| Command | Operand | Handling | Uses | Samples | Native evidence | Docs |
|---|---|---|---:|---|---|---|
| `CG` | `A` | READ | 3532 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:23 |
| `CG` | `DXBUF` | READ | 4 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `CG` | `DXDRAW` | READ | 4 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `CG` | `E` | READ | 4705 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:23 |
| `CG` | `F` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `FBX` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FBY` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FCX` | READ | 34 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `CG` | `FCY` | READ | 34 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `CG` | `FID` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:717 |
| `CG` | `FILE` | READ | 4184 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:23 |
| `CG` | `FMD` | READ | 6 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FQU` | READ | 2 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FRX` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FRY` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FRZ` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FSD` | READ | 6 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FX` | READ | 70 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `FY` | READ | 70 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `ID` | READ | 10758 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `IDNO` | READ | 481 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `LINT` | READ | 22 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `LINT2` | READ | 32 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `MIPMAP` | READ | 11 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `MODE` | PART | 328 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [historical row kernels in ten builds, modes 0..18; bounded inputs and replaced-state limits below](#cg-function-scope) | none |
| `CG` | `NO` | READ | 1746 | four-leaf, eroge | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `REMALLOC` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:876 |
| `CG` | `SX` | READ | 497 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `SY` | READ | 474 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `T` | READ | 100 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [historical row kernels in ten builds, modes 0..18; bounded inputs and replaced-state limits below](#cg-function-scope) | graphics.md:23 |
| `CG` | `TA` | READ | 34 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:717 |
| `CG` | `TEX` | READ | 45 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:717 |
| `CG` | `TID` | READ | 78 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [historical row kernels in ten builds, modes 0..18; bounded inputs and replaced-state limits below](#cg-function-scope) | graphics.md:539 |
| `CG` | `TNO` | READ | 10 | four-leaf, eroge | Not inspected (no scoped entry in this ledger) | none |
| `CG` | `TSX` | READ | 3 | euphoria, neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `TSY` | READ | 3 | euphoria, neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:907 |
| `CG` | `X` | READ | 3931 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `Y` | READ | 3969 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CG` | `Z` | READ | 4452 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGACT` | `AKARUSA` | READ | 49 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `BLUR5` | READ | 10 | erewhon, maggot, fraternite, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `BLUR6` | READ | 4 | erewhon, maggot, fraternite, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `BNO` | READ | 93 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:630 |
| `CGACT` | `BOTTOM` | READ | 5 | eroge, euphoria | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `COPY` | READ | 4 | four-leaf, eroge | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:630 |
| `CGACT` | `COPY2` | READ | 1031 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:643 |
| `CGACT` | `FSX` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `FSY` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `FX` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `FX2` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `FY` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `FY2` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `GRADATION` | READ | 2 | neko-nin, drapri | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `ID` | READ | 4184 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:643 |
| `CGACT` | `ID2` | READ | 1582 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:643 |
| `CGACT` | `ID3` | READ | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:643 |
| `CGACT` | `IDNO` | READ | 1 | drapri | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `CGACT` | `LEFT` | READ | 5 | eroge, euphoria | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `MEIDO` | READ | 94 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `MERGE` | READ | 56 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:630 |
| `CGACT` | `MERGE2` | READ | 236 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `MOSAIC` | READ | 4 | four-leaf, eroge | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:742 |
| `CGACT` | `NO` | READ | 205 | four-leaf, eroge | Not inspected (no scoped entry in this ledger) | ymv.md:130 |
| `CGACT` | `NO2` | READ | 69 | four-leaf, eroge | Not inspected (no scoped entry in this ledger) | ymv.md:130 |
| `CGACT` | `NO3` | READ | 1 | eroge | Not inspected (no scoped entry in this ledger) | ymv.md:130 |
| `CGACT` | `RECTPAINT` | READ | 51 | four-leaf, eroge, neko-nin | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:837 |
| `CGACT` | `RECTPAINT2` | READ | 560 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `RECTPAINT3` | READ | 838 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `RESIZE` | READ | 168 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:630 |
| `CGACT` | `REVERSE` | READ | 42 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:742 |
| `CGACT` | `RIGHT` | READ | 5 | eroge, euphoria | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `ROTATION` | READ | 10 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:742 |
| `CGACT` | `SAIDO` | READ | 60 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `SET` | READ | 1822 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:101 |
| `CGACT` | `SET2` | READ | 2 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:658 |
| `CGACT` | `SETSTR` | READ | 446 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:643 |
| `CGACT` | `SIZE` | READ | 352 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | graphics.md:113 |
| `CGACT` | `SIZE2` | READ | 104 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `SIZE3` | PART | 2 | four-leaf, eroge | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `SIZE4` | PART | 29 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `SIZE5` | PART | 15 | fraternite, neko-nin, drapri | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `SWAP` | READ | 1 | four-leaf | Not inspected (no scoped entry in this ledger) | graphics.md:630 |
| `CGACT` | `SWAP2` | READ | 2 | four-leaf, eroge | Not inspected (no scoped entry in this ledger) | graphics.md:643 |
| `CGACT` | `SX` | READ | 488 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:151 |
| `CGACT` | `SY` | READ | 488 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:151 |
| `CGACT` | `TEXCOPY` | READ | 4 | neko-nin, drapri | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `TEXSSCOPY` | READ | 2 | neko-nin, drapri | Disassembly only: [selected 247/290/481/500/555 dispatcher/kernel instructions; per-operation execution receipts not mapped](formats/graphics.md#bitmap-effects-and-texture-readback) | none |
| `CGACT` | `TEXT` | READ | 446 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:101 |
| `CGACT` | `TOP` | READ | 5 | eroge, euphoria | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `TRANSITION` | READ | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:630 |
| `CGACT` | `X` | READ | 1130 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:151 |
| `CGACT` | `X2` | READ | 436 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGACT` | `Y` | READ | 1388 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:658 |
| `CGACT` | `Y2` | READ | 672 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CGEND` | `ID` | READ | 2736 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | none |
| `CGEND` | `IDNO` | READ | 200 | neko-nin, drapri | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | vm.md:596 |
| `CGEND` | `NO` | READ | 264 | four-leaf, eroge | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | none |
| `CGINFO` | `A` | READ | 1 | eroge | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `COLOR` | READ | 66 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:83 |
| `CGINFO` | `E` | READ | 1 | eroge | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `EXIST` | READ | 168 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:81 |
| `CGINFO` | `ID` | READ | 1341 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:39 |
| `CGINFO` | `IDNO` | READ | 2 | neko-nin, drapri | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:39 |
| `CGINFO` | `LET` | READ | 1341 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `CGINFO` | `LINT` | READ | 7 | neko-nin | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `LINT2` | READ | 6 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `NO` | READ | 103 | four-leaf, eroge | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:39 |
| `CGINFO` | `ONMOUSE` | READ | 64 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:355 |
| `CGINFO` | `ONMOUSE2` | READ | 116 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [layer/property handlers and hit-query branches](formats/graphics.md#layers-and-composition) | graphics.md:355 |
| `CGINFO` | `SET` | READ | 66 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:83 |
| `CGINFO` | `SET2` | READ | 66 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:83 |
| `CGINFO` | `SX` | READ | 423 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `SY` | READ | 461 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `X` | READ | 8 | eroge, neko-nin, drapri | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CGINFO` | `Y` | READ | 20 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `CLIPACT` | `SET` | STOP | 8 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `CLIPACT` | `TEXT` | STOP | 8 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `DEBUGLIST` | `ADD` | NOOP | 47 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `DEBUGLIST` | `STR` | NOOP | 47 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `DIALOG` | `CAPTION` | READ | 185 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `DIALOG` | `DEFBUTTON` | READ | 27 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:619 |
| `DIALOG` | `DEFSTR` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:379 |
| `DIALOG` | `INPUT` | PART | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:379 |
| `DIALOG` | `LET` | READ | 158 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:379 |
| `DIALOG` | `LETSTR` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:379 |
| `DIALOG` | `OKCANCEL` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `DIALOG` | `STR` | READ | 185 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `DIALOG` | `YESNO` | READ | 140 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `DIALOG` | `YESNOCANCEL` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `END` | `RESTART` | PART | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | sound.md:25 |
| `ERROR` | `COM_CG` | PART | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [release no-op and selected diagnostic flags/consumers](formats/vm.md#native-stubs) | graphics.md:90 |
| `FILEACT` | `BMP` | PART | 2 | neko-nin, drapri | Function comparison: [three fixed-Drapri CPU bitmap sizes; decoded pixels match, header differs; other source types unsupported](#fileact-image-writer-scope) | vm.md:1045 |
| `FILEACT` | `CGCASH` | PART | 43 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected registration/cache branches; caches not modeled](formats/vm.md#registered-resources-within-version-555) | vm.md:856 |
| `FILEACT` | `COPY` | PART | 14 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `CREATE` | PART | 18 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `DELETE` | PART | 141 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `EXEC` | PART | 34 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `FILE` | PART | 281 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `FILE2` | PART | 14 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `FOLDER` | PART | 18 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `ID` | PART | 19 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [CPU bitmap lookup/export branch; group, texture and YMV sources unsupported; writer comparisons do not execute selection](formats/vm.md#file-actions) | vm.md:1045 |
| `FILEACT` | `JPG` | PART | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [20 bounded writer inputs in five fixed builds; includes byte-identical Drapri 3x2 q90; other source types unsupported](#fileact-image-writer-scope) | vm.md:1045 |
| `FILEACT` | `NO` | PART | 1 | eroge | Disassembly only: [290 numbered CPU bitmap lookup; writer comparisons do not execute selection; group, texture and YMV sources unsupported](formats/vm.md#file-actions) | vm.md:1045 |
| `FILEACT` | `PARAM` | PART | 24 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [nine handlers from 247 to 555; file-chain order, EXEC targets and Drapri path normalization](formats/vm.md#file-actions) | vm.md:923 |
| `FILEACT` | `PNG` | PART | 9 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [Drapri writer/YSPNG ordinal 3, bounded 3x2 pixels and source-alpha effects; streams differ; other source types unsupported](#fileact-image-writer-scope) | vm.md:1045 |
| `FILEACT` | `SOUNDCASH` | PART | 30 | euphoria, erewhon, maggot, fraternite, sacrifice | Disassembly only: [selected registration/cache branches; caches not modeled](formats/vm.md#registered-resources-within-version-555) | vm.md:856 |
| `FILEINFO` | `CGFILE` | READ | 10 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `FILEINFO` | `EXIST` | READ | 190 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FILEINFO` | `FILE` | READ | 189 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FILEINFO` | `LET` | READ | 199 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `FILEINFO` | `RELATION` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FLASH` | `FILE` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FLASH` | `PLAY` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FLASHINFO` | `LET` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FLASHINFO` | `PLAY` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FLT` | `SET` | READ | 2968 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `FONT` | `ANTIALIASING` | READ | 42 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FONT` | `BNO` | READ | 171 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONT` | `BOLD` | READ | 97 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FONT` | `COLOR` | READ | 329 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONT` | `COLOR2` | READ | 311 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONT` | `DRAWMODE` | READ | 108 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FONT` | `GRADATION` | READ | 62 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `FONT` | `NAME` | READ | 107 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONT` | `ROTATION` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | none |
| `FONT` | `SIZE` | READ | 3 | four-leaf | Not inspected (no scoped entry in this ledger) | graphics.md:630 |
| `FONT` | `SX` | READ | 145 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:107 |
| `FONT` | `SY` | READ | 145 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:111 |
| `FONTINFO` | `COLOR` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONTINFO` | `COLOR2` | READ | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONTINFO` | `LANG` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONTINFO` | `LET` | READ | 70 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `FONTINFO` | `NAME` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [font fields, query priorities and glyph paths; no full text-frame comparison claimed](formats/graphics.md#text-and-windows-font-selection) | graphics.md:127 |
| `FONTINFO` | `NO` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:109 |
| `FONTINFO` | `NUM` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:127 |
| `FONTINFO` | `SIZE` | READ | 1 | four-leaf | Not inspected (no scoped entry in this ledger) | none |
| `FONTINFO` | `SX` | READ | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:129 |
| `FONTINFO` | `SY` | READ | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:129 |
| `FPS` | `SET` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | none |
| `FPS` | `SKIP` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:379 |
| `GO` | `#` | READ | 7285 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | ybn.md:151 |
| `GOSUB` | `#` | READ | 354570 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | ybn.md:151 |
| `GOSUB` | `PFLT` | READ | 21257 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT2` | READ | 33158 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT3` | READ | 1909 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT4` | READ | 1789 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT5` | READ | 1664 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT6` | READ | 1668 | four-leaf, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT7` | READ | 232 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT8` | READ | 232 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PFLT9` | READ | 232 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT` | READ | 171306 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT10` | READ | 37 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT11` | READ | 5 | erewhon, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT16` | READ | 2 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT2` | READ | 110527 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT3` | READ | 192526 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT4` | READ | 151741 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT5` | READ | 136456 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT6` | READ | 92255 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT7` | READ | 17115 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT8` | READ | 10084 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PINT9` | READ | 8194 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR` | READ | 142315 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR10` | READ | 151 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR12` | READ | 2 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR2` | READ | 136507 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR3` | READ | 35176 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR4` | READ | 36876 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR5` | READ | 12796 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR6` | READ | 4101 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR7` | READ | 3486 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR8` | READ | 4030 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `GOSUB` | `PSTR9` | READ | 1173 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `IFBREAK` | `LV` | READ | 64 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `IFCONTINUE` | `LV` | READ | 4 | four-leaf | Not inspected (no scoped entry in this ledger) | none |
| `INPUT` | `KEY` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `INPUT` | `MOUSE` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `INPUT` | `PAD` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | graphics.md:372 |
| `INT` | `SET` | READ | 33192 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `LABELINFO` | `#` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LABELINFO` | `EXIST` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LABELINFO` | `LET` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LOAD` | `DNO` | FIXED | 3189 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LOAD` | `FILE` | FIXED | 2041 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LOAD` | `G_FLT2` | PART | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed Erewhon compiled kind2 FILE/MEM loads; fixtures and limits](formats/save.md#load-group-flags); other builds and kinds open | save.md |
| `LOAD` | `G_FLT3` | PART | 6 | erewhon, maggot, sacrifice | Function comparison: [fixed Erewhon compiled kind2 FILE/MEM loads; fixtures and limits](formats/save.md#load-group-flags); other builds and kinds open | save.md |
| `LOAD` | `G_INT2` | PART | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed Erewhon compiled kind2 FILE/MEM loads; fixtures and limits](formats/save.md#load-group-flags); other builds and kinds open | save.md |
| `LOAD` | `G_INT3` | PART | 6 | erewhon, maggot, sacrifice | Function comparison: [fixed Erewhon compiled kind2 FILE/MEM loads; fixtures and limits](formats/save.md#load-group-flags); other builds and kinds open | save.md |
| `LOAD` | `G_STR2` | PART | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed Erewhon compiled kind2 FILE/MEM loads; fixtures and limits](formats/save.md#load-group-flags); other builds and kinds open | save.md |
| `LOAD` | `G_STR3` | PART | 6 | erewhon, maggot, sacrifice | Function comparison: [fixed Erewhon compiled kind2 FILE/MEM loads; fixtures and limits](formats/save.md#load-group-flags); other builds and kinds open | save.md |
| `LOAD` | `ID` | PART | 23 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Bidirectional comparison: [fixed Erewhon/Drapri CPU bitmap FILE/MEM read-back and recreation defaults](formats/save.md#image-records); full recovery pending | save.md |
| `LOAD` | `LET` | FIXED | 3139 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `LOAD` | `MEM` | FIXED | 1148 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LOAD` | `NO` | PART | 2 | four-leaf, eroge | Disassembly only: [CPU bitmap number in 247 and 290](formats/save.md#older-image-records) | save.md |
| `LOOP` | `SET` | READ | 12330 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:245 |
| `LOOPBREAK` | `LV` | READ | 38 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `LOOPCONTINUE` | `LV` | READ | 2 | four-leaf, eroge | Not inspected (no scoped entry in this ledger) | vm.md:503 |
| `MATH` | `ATAN2` | READ | 9 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:416 |
| `MATH` | `COS` | READ | 65 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:416 |
| `MATH` | `LET` | READ | 228 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `MATH` | `POW` | PART | 35 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:458 |
| `MATH` | `RND` | READ | 29 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:317 |
| `MATH` | `SET` | READ | 228 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `MATH` | `SET2` | READ | 73 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:317 |
| `MATH` | `SIN` | READ | 61 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:416 |
| `MATH` | `SQRT` | READ | 29 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:416 |
| `MATH3D` | `FLT` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [481/555 command and calculator; extreme CRT last bits open](formats/math3d.md#original-handlers) | vm.md:351 |
| `MATH3D` | `INT` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [481/555 command and calculator; extreme CRT last bits open](formats/math3d.md#original-handlers) | none |
| `MENU` | `A` | READ | 98 | four-leaf, eroge | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENU` | `CODE` | PART | 40 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENU` | `ID` | PART | 167 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENU` | `NAME` | PART | 69 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENU` | `Z` | PART | 62 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENUINFO` | `A` | PART | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENUINFO` | `ID` | PART | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MENUINFO` | `LET` | PART | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [247/290 handlers; 555 native function checks](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `MOUSE` | `CLICK` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:355 |
| `MOUSE` | `CURSOR` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `MOUSE` | `HX` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | none |
| `MOUSE` | `HY` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented desktop/input branches; host behavior is a separate boundary](formats/graphics.md#windows-desktop) | none |
| `MOUSE` | `ID` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `MOUSE` | `MODE` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:355 |
| `MOUSE` | `TIME` | READ | 15 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:355 |
| `MOUSE` | `WHEEL` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:355 |
| `MOVIE` | `FILE` | READ | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIE` | `PLAY` | READ | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIE` | `SX` | READ | 25 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIE` | `SY` | READ | 25 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIE` | `VOLUME` | READ | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIE` | `X` | READ | 21 | erewhon, maggot, fraternite, neko-nin, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIE` | `Y` | READ | 21 | erewhon, maggot, fraternite, neko-nin, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:178 |
| `MOVIEINFO` | `CODEC` | READ | 19 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | movie.md:15 |
| `MOVIEINFO` | `LET` | READ | 50 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | none |
| `MOVIEINFO` | `PLAY` | READ | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [versioned command and backend call chains; end-to-end original playback open](formats/movie.md#playback-window) | none |
| `PRODUCT` | `COM` | PART | 116 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [selected COM/resource registration branches; remaining branches open](formats/vm.md#product-commands-and-external-text) | graphics.md:339 |
| `PRODUCT` | `LET` | PART | 45 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:596 |
| `PRODUCT` | `PINT` | PART | 25 | eroge, erewhon, maggot, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `PRODUCT` | `PINT2` | PART | 23 | eroge, erewhon, maggot, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `PRODUCT` | `PINT3` | PART | 2 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `PRODUCT` | `PSTR` | PART | 44 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `PRODUCT` | `PSTR2` | PART | 6 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT` | READ | 125 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT2` | READ | 80 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT3` | READ | 74 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT4` | READ | 58 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT5` | READ | 58 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT6` | READ | 14 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT7` | READ | 58 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT8` | READ | 14 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RFLT9` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT` | READ | 1594 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT2` | READ | 325 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT3` | READ | 104 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT4` | READ | 65 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT5` | READ | 48 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT6` | READ | 70 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT7` | READ | 25 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT8` | READ | 15 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RINT9` | READ | 4 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR` | READ | 442 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR10` | READ | 19 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR2` | READ | 67 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR3` | READ | 66 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR4` | READ | 40 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR5` | READ | 27 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR6` | READ | 27 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR7` | READ | 27 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR8` | READ | 34 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `RETURN` | `RSTR9` | READ | 19 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `SAVE` | `DNO` | READ | 1978 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [bounded fixed-555 typed record snapshots and low-DWORD selection](formats/save.md); other layouts have format tests | save.md |
| `SAVE` | `FILE` | READ | 66 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [bounded fixed-555 variable FILE read-back](formats/save.md); [bounded modern startup paths](formats/save.md#startup-paths); other paths and full recovery remain open | save.md |
| `SAVE` | `G_FLT2` | READ | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed-555 presence-based class/type selection and FILE/MEM read-back](formats/save.md#variable-groups); 481 inspected statically | save.md |
| `SAVE` | `G_FLT3` | READ | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed-555 presence-based class/type selection and FILE/MEM read-back](formats/save.md#variable-groups); 481 inspected statically | save.md |
| `SAVE` | `G_INT2` | READ | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed-555 presence-based class/type selection and FILE/MEM read-back](formats/save.md#variable-groups); 481 inspected statically | save.md |
| `SAVE` | `G_INT3` | READ | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed-555 presence-based class/type selection and FILE/MEM read-back](formats/save.md#variable-groups); 481 inspected statically | save.md |
| `SAVE` | `G_STR2` | READ | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed-555 presence-based class/type selection and FILE/MEM read-back](formats/save.md#variable-groups); 481 inspected statically | save.md |
| `SAVE` | `G_STR3` | READ | 3 | erewhon, maggot, sacrifice | Function comparison: [fixed-555 presence-based class/type selection and FILE/MEM read-back](formats/save.md#variable-groups); 481 inspected statically | save.md |
| `SAVE` | `ID` | PART | 11 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Bidirectional comparison: [fixed Erewhon/Drapri CPU bitmap FILE/MEM read-back and recreation defaults](formats/save.md#image-records); full recovery pending | save.md |
| `SAVE` | `MEM` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [bounded fixed-555 memory-bank and bundle read-back](formats/save.md); 481 layout covered by format tests | save.md |
| `SAVE` | `SET` | READ | 1949 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Function comparison: [bounded fixed-555 scalar/array/string snapshots](formats/save.md) | save.md |
| `SOUND` | `E` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:44 |
| `SOUND` | `END` | READ | 15 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `FADE` | READ | 121 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `FILE` | READ | 149 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:37 |
| `SOUND` | `ID` | READ | 596 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:37 |
| `SOUND` | `LOOP` | READ | 79 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `NO` | READ | 65 | four-leaf, eroge | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `PAN` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `PAUSE` | READ | 26 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:512 |
| `SOUND` | `PITCH` | READ | 11 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `PLAY` | READ | 238 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:231 |
| `SOUND` | `RESTART` | READ | 13 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `START` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUND` | `VOLUME` | READ | 234 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUNDEND` | `ID` | READ | 46 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:29 |
| `SOUNDEND` | `NO` | READ | 5 | four-leaf, eroge | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:29 |
| `SOUNDINFO` | `CODEC` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `SOUNDINFO` | `DATALEFT` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `SOUNDINFO` | `DATARIGHT` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `SOUNDINFO` | `ID` | READ | 164 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:29 |
| `SOUNDINFO` | `LET` | READ | 164 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | sound.md:252 |
| `SOUNDINFO` | `NO` | READ | 9 | four-leaf, eroge | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:29 |
| `SOUNDINFO` | `PLAY` | READ | 81 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | sound.md:174 |
| `SOUNDINFO` | `TIME` | READ | 30 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `SOUNDINFO` | `TOTALTIME` | READ | 23 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#sound-function-scope) | none |
| `STR` | `SET` | READ | 8714 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `SYSTEM` | `BACKGROUNDEXEC` | READ | 40 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:281 |
| `SYSTEM` | `SCREENSAVER` | READ | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `SYSTEM` | `SX` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:3 |
| `SYSTEM` | `SY` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:3 |
| `SYSTEMINFO` | `LET` | READ | 27 | erewhon, maggot, fraternite, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `SYSTEMINFO` | `NO` | READ | 18 | erewhon, maggot, fraternite, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:136 |
| `SYSTEMINFO` | `SCRIPTFILE` | READ | 7 | erewhon, maggot, fraternite, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:91 |
| `SYSTEMINFO` | `SCRIPTNUM` | READ | 9 | erewhon, maggot, fraternite, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:91 |
| `SYSTEMINFO` | `TEXTNUM` | READ | 11 | erewhon, maggot, fraternite, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:136 |
| `TASK` | `#` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASK` | `E` | READ | 36 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASK` | `ID` | READ | 47 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASK` | `RESTART` | READ | 11 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASK` | `SCRIPTPOS` | READ | 12 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:82 |
| `TASK` | `TINT` | READ | 13 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASK` | `TINT2` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASK` | `TINT3` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASK` | `TINT4` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASK` | `Z` | READ | 21 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASKEND` | `ID` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASKINFO` | `EXIST` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASKINFO` | `FILE` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:96 |
| `TASKINFO` | `FILE0` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:96 |
| `TASKINFO` | `FILENO` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:96 |
| `TASKINFO` | `FILENO0` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:96 |
| `TASKINFO` | `ID` | READ | 92 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:75 |
| `TASKINFO` | `LET` | READ | 154 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TASKINFO` | `LINE` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:96 |
| `TASKINFO` | `LINE0` | READ | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:96 |
| `TASKINFO` | `NEXTVOICE` | READ | 16 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | sound.md:751 |
| `TASKINFO` | `SCRIPTPOS` | READ | 21 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | vm.md:82 |
| `TASKINFO` | `TEXTLINE` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [inspected handlers and saved-position layouts; full fetch/scheduler chain open](formats/vm.md#entry-and-input) | none |
| `TEXT` | `CLEAR` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:191 |
| `TEXT` | `FILE` | PART | 4 | neko-nin, drapri | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#text-function-scope) | vm.md:518 |
| `TEXT` | `LET` | PART | 4 | neko-nin, drapri | Disassembly only: [documented instruction path; a separate operand execution receipt is not linked here](#text-function-scope) | vm.md:518 |
| `TEXT` | `OUTPUTMODE` | READ | 6 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite | Not inspected (no scoped entry in this ledger) | graphics.md:166 |
| `TEXT` | `RETURN` | READ | 1 | four-leaf | Not inspected (no scoped entry in this ledger) | graphics.md:191 |
| `TRAY` | `E` | STOP | 16 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TRAY` | `ID` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TRAY` | `MENUID` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `TRAY` | `NAME` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `COPY` | READ | 119 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:302 |
| `VARACT` | `CUT` | READ | 56 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:302 |
| `VARACT` | `G_FLT3` | READ | 3 | erewhon, maggot, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `G_INT3` | READ | 3 | erewhon, maggot, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `G_STR3` | READ | 3 | erewhon, maggot, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `INIT` | READ | 3 | erewhon, maggot, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `LENGTH` | READ | 175 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `LET` | READ | 149 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `VARACT` | `LOWER` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `LOWER2` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `POP` | READ | 681 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:302 |
| `VARACT` | `POS` | READ | 175 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `PUSH` | READ | 624 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:302 |
| `VARACT` | `SET` | READ | 2246 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `VARACT` | `UPPER` | READ | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARACT` | `UPPER2` | READ | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARINFO` | `DIMSIZE` | READ | 736 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:302 |
| `VARINFO` | `LENGTH` | READ | 118 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARINFO` | `LET` | READ | 897 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `VARINFO` | `NO` | READ | 18 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:326 |
| `VARINFO` | `NO2` | READ | 4 | neko-nin, drapri | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:326 |
| `VARINFO` | `SEARCH` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARINFO` | `SET` | READ | 897 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | none |
| `VARINFO` | `SJISCODE` | READ | 12 | neko-nin, drapri | Not inspected (no scoped entry in this ledger) | none |
| `VARINFO` | `STR` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `VARINFO` | `STRFIRST` | READ | 4 | neko-nin, drapri | Disassembly only: [getter/arithmetic instructions and bounded hardware instruction sequences; not a complete VM call](formats/vm.md#expression-evaluation) | vm.md:326 |
| `VARINFO` | `STRTYPE` | READ | 13 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:302 |
| `WAIT` | `FRAME` | READ | 2261 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:160 |
| `WAIT` | `TIME` | READ | 198 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | vm.md:206 |
| `WINDOW` | `ACTIVE` | READ | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:366 |
| `WINDOW` | `CAPTION` | READ | 63 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOW` | `CGID` | READ | 27 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOW` | `CLOSEMODE` | READ | 36 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOW` | `E` | READ | 1 | euphoria | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOW` | `FLASH` | READ | 12 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOW` | `FLASHTIME` | READ | 12 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOW` | `FULLSCREEN` | READ | 63 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:270 |
| `WINDOW` | `MAXIMIZE` | READ | 20 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:260 |
| `WINDOW` | `MENUID` | PART | 2 | four-leaf, eroge | Disassembly only: [247/290 binders; fullscreen bars use the main window](formats/menus.md#four-leaf-and-eroge) | menus.md:3 |
| `WINDOW` | `MINIMIZE` | READ | 24 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:260 |
| `WINDOW` | `MINMODE` | READ | 4 | erewhon, maggot, fraternite, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOW` | `NO` | READ | 325 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOW` | `RESIZE` | READ | 8 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOW` | `SX` | READ | 33 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:3 |
| `WINDOW` | `SY` | READ | 33 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:3 |
| `WINDOW` | `WSX` | READ | 38 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:233 |
| `WINDOW` | `WSY` | READ | 38 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:233 |
| `WINDOW` | `X` | READ | 41 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOW` | `Y` | READ | 41 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOW` | `Z` | READ | 43 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:39 |
| `WINDOWINFO` | `ACTIVE` | READ | 12 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:366 |
| `WINDOWINFO` | `CAPTION` | READ | 97 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOWINFO` | `DISPLAYNO` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOWINFO` | `EXIST` | READ | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOWINFO` | `FULLSCREEN` | READ | 24 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:270 |
| `WINDOWINFO` | `FULLSCREEN2` | READ | 26 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOWINFO` | `LET` | READ | 282 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:366 |
| `WINDOWINFO` | `NO` | READ | 282 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:270 |
| `WINDOWINFO` | `SX` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:270 |
| `WINDOWINFO` | `SY` | READ | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:270 |
| `WINDOWINFO` | `WSX` | READ | 13 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOWINFO` | `WSY` | READ | 13 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | none |
| `WINDOWINFO` | `X` | READ | 21 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:303 |
| `WINDOWINFO` | `Y` | READ | 21 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Not inspected (no scoped entry in this ledger) | graphics.md:303 |
| `YMV` | `FILE` | READ | 9 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |
| `YMV` | `FRAME` | READ | 16 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | vm.md:596 |
| `YMV` | `ID` | READ | 25 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |
| `YMVEND` | `ID` | READ | 8 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |
| `YMVINFO` | `FPS` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | vm.md:596 |
| `YMVINFO` | `ID` | READ | 24 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |
| `YMVINFO` | `LET` | READ | 28 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | vm.md:596 |
| `YMVINFO` | `NUM` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |
| `YMVINFO` | `SX` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |
| `YMVINFO` | `SY` | READ | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | Disassembly only: [command/container/JPEG-wrapper branches; Pillow corpus hashes are not native-engine output](formats/ymv.md#bounds-and-verification) | ymv.md:26 |

## Historical text replay

The archived 3,000-line, choice-1 `yuris run` replay belongs to `1d718f6ba27270862edba04fcdfcff62b448c8b2`. It was not rerun for `38f16c740ccf1d5c2f1c4d20fc1357e1667fb31c` and cannot describe current stubs or original behavior. Its previous reached-stub list is intentionally not used as a current coverage measurement.

## Referenced global slots

This static inventory treats global slots below 1000 as possible engine variables; the cutoff is inferred. Prefixes remain distinct. A numerical output is not evidence that a slot is supplied correctly. A current per-slot ownership and native-value audit remains incomplete; the old supplied/not-supplied heuristic is not reused.

| YSTB | Distinct slot numbers | Distinct prefix/slot pairs | References | Native evidence |
|---:|---:|---:|---:|---|
| 247 | 155 | 160 | 2868 | Not inspected (per-slot mapping incomplete) |
| 290 | 176 | 181 | 5952 | Not inspected (per-slot mapping incomplete) |
| 481 | 177 | 177 | 38713 | Not inspected (per-slot mapping incomplete) |
| 500 | 160 | 160 | 12890 | Not inspected (per-slot mapping incomplete) |
| 555 | 192 | 192 | 27666 | Not inspected (per-slot mapping incomplete) |

## Not inventoried yet

- Per-test coverage and complete native input domains for every row.
- All expression/control tokens, private PRODUCT values and unobserved command families.
- The 50 declared commands unused by this archived corpus.
- Unrepresented executable branches, including newer commercial-500 command tables.
- Native registration/file operations, complete game saves, menu/configuration flows and endings.
- Paired original checkpoints, whole-frame/audio timelines and complete playthroughs for every supported build.
