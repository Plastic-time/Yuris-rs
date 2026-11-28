# Coverage table

Generated from commit `1d718f6` and the scripts of the nine samples. The counts come from a full disassembly of every `YSTB` file. Statuses were assigned by reading the code that `yuris play` runs. `yuris run` and `yuris render` differ.

**What this table does not show.** No row has been compared with the original engine at run time. The frame hashes and text replays in the test suite compare this project with its own earlier output. `READ` says that code reads the operand, not that the result is right. Counts are static: they include scripts a playthrough may never reach.

| Status | Meaning in `yuris play` |
|---|---|
| READ | Code reads the operand or runs the command. Correctness is a separate question. |
| PART | Handled with a known limit, named in the Where column. |
| FIXED | The script receives a constant (0, 1 or an empty string). |
| SKIP | No effect. Counted in the stub list printed at exit. |
| DROP | No effect, and nothing is reported. |
| STOP | The run ends with an error if a script reaches it. |

## What a player would see broken

Measured or read at commit `1d718f6`. Rows are ordered by how much of the game they remove. "Seen" means a rendered frame was looked at. "Read" means script and Rust code were read. "Unchecked" means nobody has tested the claim.

| # | What is wrong | Samples | Cause or place | Basis | M |
|---:|---|---|---|---|---|
| 1 | No background or character picture in the story. Non-black share of the `line:30` frame: erewhon 2.5%, maggot 3.0%, fraternite 2.6%, sacrifice 2.5%. Only the window chrome remains in neko-nin (23.0%) and drapri (26.0%). | the six 481 and 555 samples | `MATH3D` is a stub, so its output arrays stay 0. With a trial formula in an otherwise identical build, five of the six show pictures (51.7%, 97.7%, 99.9%, 100.0%, 92.2%). The formula came from euphoria's script and has not been checked against a 481 or 555 executable. | Seen, with the stub on and off | M3 |
| 2 | drapri stops before line 30 once `MATH3D` returns values. | drapri | `yst00172:0x338`, `CGACT` rejects bitmaps whose sizes differ. Hidden behind row 1. | Seen | M3 |
| 3 | Six `line:1` golden frames hold almost no picture (0.7% to 26.3% non-black), so they cannot guard one. They must be recorded again after row 1. | the six 481 and 555 samples | the stage A frames kept beside the samples | Seen | M3 |
| 4 | No sound, voice or music. | all nine | `SOUND`, `SOUNDEND`, `SOUNDINFO` | Read | M4 |
| 5 | No movies. | samples that use `MOVIE` or `YMV` | `MOVIE`, `YMV` and their queries | Read | M4 |
| 6 | Saving and loading do nothing. `LOAD` with `LET` stores 0 in its destination, including array destinations (euphoria `yst00011:0x30`, `0x44`, `0x48`). | all samples that use them | `run.rs` `effect()` | Read. A zero-byte save file changes the fraternite `line:3` frame. No genuine save file has been tried. | M5 |
| 7 | Menus, configuration and file operations do nothing. | samples that use them | `MENU`, `MENUINFO`, `FILEACT` | Read | M5 |
| 8 | Expressions that use `@10` see 0 (57 references, every sample has one). The uses look like pi (sacrifice `yst00027:0x184`, `*@10*180/`). The meaning is inferred and needs native evidence. | all nine | engine slot 10 is not supplied | Read | M3 |
| 9 | Colour filters, blur, mosaic, gradation and rotation are not drawn. | see the appendix | `CGACT` operands marked SKIP | Read | M3 |
| 10 | Textured layers ignore scale and transform operands. `CG TEX` is accepted and then ignored in 500, with no report. | see the appendix | `CG` `TSX`, `TSY`, `FRX` and others; `graphics.rs` applies `TEX` only for 481 and 555 | Read | M3 |
| 11 | Story text has no outline or shadow and is hard to read over pictures (seen in maggot and fraternite at `line:30` once row 1 is fixed; eroge is hard to read too and reaches none of these stubs, so its cause is unknown). | the six 481 and 555 samples, eroge | `CGACT TEXT SET`, `CGACT BLUR5` and `FONT BNO` are skipped (maggot to `line:30`: 4794, 1598 and 15990 times) | Seen. That these three draw the outline is inferred from the scripts. | M3 |
| 12 | Ruby is not drawn. | unknown | `WORD` inline controls are not inventoried | Read | M3 |
| 13 | Random choices follow one fixed sequence on every start. | samples that use `MATH RND` | `vm.rs` sets the generator state to 1 | Read | M3 |
| 14 | Cost after row 1 is fixed. The `line:30` render takes 17.0 s instead of 4.8 s in fraternite. | fraternite, others less | software compositing | Measured once | M3 |
| 15 | `yuris render` prints the graphics stubs and leaves out the VM stubs such as `MATH3D`, so row 1 left no trace in its output. | tool | `run.rs`, `Display::Capture` returns before `host.stubs` is printed | Seen | M3 |

The next sections are the appendix. They count scripts and say nothing about what reaches the screen.

## Appendix: totals

- Commands: 127 declared in the five `YSCM` tables, 77 used by the samples.
- Command and operand pairs: 1222 declared, 462 used (excluding unnamed operands).
- Used commands by the worst status of any instruction: READ 27, PART 12, FIXED 10, SKIP 19, DROP 2, STOP 7.
- Used pairs by status: READ 264, PART 25, FIXED 49, SKIP 109, DROP 2, STOP 13.
- Instructions, 1077570 in all: READ 1054104, PART 15590, FIXED 3651, SKIP 4151, DROP 5, STOP 69. Most are text, calls and assignments, so this share says little about pictures, sound or saves.

| Sample | YSTB | READ | PART | FIXED | SKIP | DROP | STOP |
|---|---:|---:|---:|---:|---:|---:|---:|
| four-leaf | 247 | 19946 | 1127 | 147 | 252 | 0 | 2 |
| eroge | 290 | 140890 | 1576 | 220 | 372 | 0 | 7 |
| euphoria | 500 | 164288 | 1324 | 247 | 463 | 1 | 10 |
| erewhon | 481 | 180921 | 1696 | 506 | 458 | 0 | 9 |
| maggot | 481 | 130373 | 1661 | 496 | 448 | 0 | 9 |
| fraternite | 481 | 126344 | 1628 | 466 | 430 | 0 | 9 |
| neko-nin | 555 | 98444 | 2668 | 512 | 709 | 2 | 7 |
| drapri | 555 | 77772 | 2211 | 551 | 562 | 2 | 7 |
| sacrifice | 555 | 115126 | 1699 | 506 | 457 | 0 | 9 |

## Commands

An instruction takes the worst status of its operands. The Docs column is the first paragraph that names the command, found by text search.

| Command | M | Samples | Instructions | READ | PART | FIXED | SKIP | DROP | STOP | Where | Docs |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---|
| `CG` | M3 | 9 | 10758 | 10322 | 328 |  | 107 | 1 |  | render/graphics.rs change(); unknown MODE values are skipped; TEX is ignored in 500 | graphics.md:163 observed |
| `CGACT` | M3 | 9 | 4184 | 3792 | 46 |  | 346 |  |  | render/graphics.rs act() | graphics.md:200 observed |
| `CGEND` | M3 | 9 | 2736 | 2736 |  |  |  |  |  | render/graphics.rs | vm.md:341 unlabelled |
| `CGINFO` | M3 | 9 | 1341 | 1275 |  | 66 |  |  |  | play.rs hit(), vm/layer.rs, graphics.rs layer_query() | graphics.md:144 observed |
| `CLIPACT` | M5 | 7 | 8 |  |  |  |  |  | 8 | no handler | none |
| `DEBUGLIST` | M3 | 2 | 47 |  |  |  | 47 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `DIALOG` | M3 | 9 | 185 | 176 |  |  |  |  | 9 | play.rs dialog(); text entry stops the run | vm.md:341 unlabelled |
| `ELSE` | M2 | 9 | 14047 | 14047 |  |  |  |  |  | core vm.rs | none |
| `END` | M2 | 9 | 3772 | 3764 | 8 |  |  |  |  | vm.rs; RESTART=0 ends, any other value stops the run | vm.md:210 unlabelled |
| `ERROR` | M3 | 9 | 9 |  |  |  | 9 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `FILEACT` | M5 | 9 | 299 |  |  |  | 299 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `FILEINFO` | M2 | 9 | 199 | 190 |  | 9 |  |  |  | vm.rs; RELATION is answered 0 | vm.md:341 unlabelled |
| `FLASH` | M4 | 8 | 8 |  |  |  |  |  | 8 | no handler | none |
| `FLASHEND` | M4 | 8 | 8 |  |  |  |  |  | 8 | no handler | none |
| `FLASHINFO` | M4 | 8 | 8 |  |  |  |  |  | 8 | no handler | none |
| `FLT` | M2 | 9 | 1503 | 1503 |  |  |  |  |  | core vm.rs | none |
| `FONT` | M3 | 9 | 639 | 456 |  |  | 183 |  |  | render/graphics.rs font() | graphics.md:45 observed |
| `FONTINFO` | M3 | 9 | 70 |  |  | 70 |  |  |  | run.rs effect() | vm.md:341 unlabelled |
| `FPS` | M3 | 9 | 18 |  |  |  | 18 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `F_FLT` | M2 | 2 | 263 |  | 263 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `F_INT` | M2 | 6 | 2193 |  | 2193 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `F_STR` | M2 | 6 | 321 |  | 321 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `GO` | M2 | 9 | 7285 | 7285 |  |  |  |  |  | core vm.rs | vm.md:31 observed |
| `GOSUB` | M2 | 9 | 354570 | 354570 |  |  |  |  |  | core vm.rs | vm.md:86 observed |
| `G_INT` | M2 | 1 | 91 |  | 91 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `G_STR` | M2 | 1 | 25 |  | 25 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `IF` | M2 | 9 | 57595 | 57595 |  |  |  |  |  | core vm.rs | vm.md:240 observed |
| `IFBLEND` | M2 | 9 | 14047 | 14047 |  |  |  |  |  | core vm.rs | vm.md:287 derived |
| `IFBREAK` | M2 | 9 | 64 | 64 |  |  |  |  |  | core vm.rs | none |
| `IFCONTINUE` | M2 | 3 | 7 | 7 |  |  |  |  |  | core vm.rs | none |
| `IFEND` | M2 | 9 | 57595 | 57595 |  |  |  |  |  | core vm.rs | vm.md:287 derived |
| `INPUT` | M3 | 9 | 17 |  | 17 |  |  |  |  | play.rs; PAD=1 is skipped | vm.md:341 unlabelled |
| `INT` | M2 | 9 | 17376 | 17376 |  |  |  |  |  | core vm.rs | none |
| `LABELINFO` | M2 | 9 | 9 | 9 |  |  |  |  |  | core vm.rs | none |
| `LET` | M2 | 9 | 122888 | 122888 |  |  |  |  |  | core vm.rs | vm.md:308 observed |
| `LOAD` | M5 | 9 | 3189 |  |  | 3189 |  |  |  | run.rs effect(); LET receives 0, includes LOAD MEM | vm.md:341 unlabelled |
| `LOOP` | M2 | 9 | 6165 | 6165 |  |  |  |  |  | core vm.rs | vm.md:293 observed |
| `LOOPBREAK` | M2 | 9 | 2086 | 2086 |  |  |  |  |  | core vm.rs | none |
| `LOOPCONTINUE` | M2 | 9 | 642 | 642 |  |  |  |  |  | core vm.rs | vm.md:293 observed |
| `LOOPEND` | M2 | 9 | 6165 | 6165 |  |  |  |  |  | core vm.rs | vm.md:293 observed |
| `MATH` | M2 | 9 | 228 | 199 | 29 |  |  |  |  | vm/native.rs math(); RND uses its own generator | vm.md:260 inferred |
| `MATH3D` | M3 | 6 | 6 |  |  |  | 6 |  |  | run.rs effect(); outputs keep their old values | vm.md:341 unlabelled |
| `MENU` | M5 | 9 | 167 |  |  |  | 167 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `MENUINFO` | M5 | 9 | 9 |  |  | 9 |  |  |  | run.rs effect() | vm.md:341 unlabelled |
| `MOUSE` | M3 | 9 | 34 | 28 |  |  | 6 |  |  | play.rs mouse() | graphics.md:144 observed |
| `MOVIE` | M4 | 9 | 138 |  |  |  | 138 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `MOVIEEND` | M4 | 9 | 31 |  |  |  | 31 |  |  | run.rs effect() | none |
| `MOVIEINFO` | M4 | 9 | 50 |  |  | 50 |  |  |  | run.rs effect() | vm.md:341 unlabelled |
| `PRODUCT` | M2 | 7 | 116 |  | 116 |  |  |  |  | vm.rs, vm/file_text.rs; other COM values answer 0 or an empty string | vm.md:328 observed |
| `RETURN` | M2 | 9 | 21048 | 21048 |  |  |  |  |  | core vm.rs | vm.md:204 unlabelled |
| `RETURNCODE` | M3 | 7 | 156215 | 156215 |  |  |  |  |  | vm.rs when the sample has a text buffer; neko-nin and drapri reach run.rs effect(), which ignores it | vm.md:125 observed |
| `SAVE` | M5 | 9 | 2055 |  |  |  | 2055 |  |  | run.rs effect(); includes SAVE MEM | vm.md:341 unlabelled |
| `SAVEEND` | M5 | 9 | 51 |  |  |  | 51 |  |  | run.rs effect(); includes SAVE MEM | vm.md:341 unlabelled |
| `SOUND` | M4 | 9 | 596 |  |  |  | 596 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `SOUNDEND` | M4 | 9 | 46 |  |  |  | 46 |  |  | run.rs effect() | none |
| `SOUNDINFO` | M4 | 9 | 164 |  |  | 164 |  |  |  | run.rs effect() | vm.md:341 unlabelled |
| `STR` | M2 | 9 | 4488 | 4488 |  |  |  |  |  | core vm.rs | vm.md:39 derived |
| `SYSTEM` | M3 | 8 | 54 | 54 |  |  |  |  |  | play.rs | graphics.md:120 observed |
| `SYSTEMINFO` | M2 | 4 | 27 | 16 |  | 11 |  |  |  | core vm.rs | vm.md:341 unlabelled |
| `S_FLT` | M2 | 9 | 564 |  | 564 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `S_INT` | M2 | 9 | 9770 |  | 9770 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `S_STR` | M2 | 9 | 1748 |  | 1748 |  |  |  |  | no dispatch arm, so executing one would stop the run; YSVR supplies initial values. Not executed in short traces of three samples | none |
| `TASK` | M2 | 9 | 76 |  | 64 |  |  |  | 12 | vm.rs task(); a nonempty SCRIPTPOS stops the run | vm.md:75 derived |
| `TASKEND` | M2 | 9 | 20 | 20 |  |  |  |  |  | core vm.rs | vm.md:75 derived |
| `TASKINFO` | M2 | 9 | 154 | 99 |  | 55 |  |  |  | vm.rs task_info() | vm.md:86 observed |
| `TEXT` | M3 | 9 | 20 | 4 | 7 |  | 9 |  |  | vm.rs; FILE in 555, CLEAR=1 where the sample has a text buffer | graphics.md:45 observed |
| `TRAY` | M5 | 8 | 16 |  |  |  |  |  | 16 | no handler | none |
| `VARACT` | M2 | 9 | 2249 | 2249 |  |  |  |  |  | vm/native.rs variables() | vm.md:250 derived |
| `VARINFO` | M2 | 9 | 897 | 893 |  |  |  | 4 |  | vm/native.rs variables() | vm.md:250 derived |
| `WAIT` | M3 | 9 | 2459 | 2459 |  |  |  |  |  | vm.rs, vm/realtime.rs | graphics.md:169 observed |
| `WINDOW` | M3 | 9 | 325 | 323 |  |  | 2 |  |  | play.rs window() | graphics.md:27 observed |
| `WINDOWINFO` | M3 | 9 | 282 | 282 |  |  |  |  |  | play.rs window_info() | graphics.md:144 observed |
| `WORD` | M2 | 7 | 168234 | 168234 |  |  |  |  |  | core vm.rs | graphics.md:66 observed |
| `YMV` | M4 | 7 | 25 |  |  |  | 25 |  |  | run.rs effect() | vm.md:341 unlabelled |
| `YMVEND` | M4 | 7 | 10 |  |  |  | 10 |  |  | run.rs effect() | none |
| `YMVINFO` | M4 | 7 | 28 |  |  | 28 |  |  |  | run.rs effect() | vm.md:341 unlabelled |
| `_` | M2 | 6 | 12738 | 12738 |  |  |  |  |  | core vm.rs | graphics.md:51 observed |

## Stubs reached in text replays

3,000 lines per sample in `yuris run` at this commit, always taking choice 1. `play` draws, so its set differs. A command that is missing here may still be reached on another route.

| Stub | Samples | Calls |
|---|---:|---:|
| `CG drawing` | 9 | 17575736 |
| `CGINFO` | 7 | 3430308 |
| `DEBUGLIST` | 2 | 92042 |
| `ERROR` | 9 | 9 |
| `FILEACT` | 9 | 6645 |
| `FONT` | 9 | 2221628 |
| `FONTINFO` | 9 | 1450022 |
| `FPS` | 9 | 9 |
| `INPUT` | 9 | 9 |
| `MATH3D` | 6 | 57665 |
| `MENU` | 2 | 143 |
| `MOUSE` | 9 | 26 |
| `MOVIE` | 2 | 6 |
| `MOVIEEND` | 2 | 2 |
| `MOVIEINFO` | 2 | 2 |
| `PRODUCT` | 4 | 216 |
| `RETURNCODE` | 6 | 17533 |
| `SAVE` | 9 | 1155892 |
| `SAVEEND` | 9 | 6885 |
| `SOUND` | 9 | 1097948 |
| `SOUNDEND` | 9 | 81835 |
| `SOUNDINFO` | 8 | 101136 |
| `SYSTEM` | 8 | 460 |
| `SYSTEMINFO` | 1 | 73629 |
| `TASKINFO` | 7 | 23492 |
| `TEXT` | 6 | 13 |
| `WINDOW` | 9 | 281 |
| `WINDOWINFO` | 9 | 907376 |
| `YMV` | 2 | 68 |
| `YMVEND` | 2 | 33 |
| `YMVINFO` | 2 | 136 |

## Operands that are not READ

| Command | Operand | Status | Uses | Samples | Docs |
|---|---|---|---:|---|---|
| `CG` | `DXBUF` | SKIP | 4 | neko-nin, drapri | graphics.md:216 observed |
| `CG` | `DXDRAW` | SKIP | 4 | neko-nin, drapri | graphics.md:216 observed |
| `CG` | `FBX` | SKIP | 12 | neko-nin, drapri | none |
| `CG` | `FBY` | SKIP | 12 | neko-nin, drapri | none |
| `CG` | `FCX` | SKIP | 34 | neko-nin, drapri | none |
| `CG` | `FCY` | SKIP | 34 | neko-nin, drapri | none |
| `CG` | `FMD` | SKIP | 6 | neko-nin, drapri | none |
| `CG` | `FQU` | SKIP | 2 | neko-nin, drapri | none |
| `CG` | `FRX` | SKIP | 12 | neko-nin, drapri | none |
| `CG` | `FRY` | SKIP | 12 | neko-nin, drapri | none |
| `CG` | `FRZ` | SKIP | 12 | neko-nin, drapri | none |
| `CG` | `FSD` | SKIP | 6 | neko-nin, drapri | none |
| `CG` | `FX` | SKIP | 70 | neko-nin, drapri | none |
| `CG` | `FY` | SKIP | 70 | neko-nin, drapri | none |
| `CG` | `MIPMAP` | SKIP | 11 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CG` | `MODE` | PART | 328 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | graphics.md:27 observed |
| `CG` | `REMALLOC` | SKIP | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CG` | `TEX` | PART | 45 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | graphics.md:216 observed |
| `CG` | `TSX` | SKIP | 3 | euphoria, neko-nin, drapri | none |
| `CG` | `TSY` | SKIP | 3 | euphoria, neko-nin, drapri | none |
| `CGACT` | `AKARUSA` | SKIP | 49 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `BLUR5` | SKIP | 10 | erewhon, maggot, fraternite, sacrifice | graphics.md:234 unlabelled |
| `CGACT` | `BLUR6` | SKIP | 4 | erewhon, maggot, fraternite, sacrifice | none |
| `CGACT` | `BNO` | SKIP | 93 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | graphics.md:234 unlabelled |
| `CGACT` | `FSX` | SKIP | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `FSY` | SKIP | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `FX` | SKIP | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `FX2` | SKIP | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `FY` | SKIP | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `FY2` | SKIP | 14 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `GRADATION` | SKIP | 2 | neko-nin, drapri | graphics.md:234 unlabelled |
| `CGACT` | `MEIDO` | SKIP | 94 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | graphics.md:234 unlabelled |
| `CGACT` | `MOSAIC` | SKIP | 4 | four-leaf, eroge | none |
| `CGACT` | `ROTATION` | SKIP | 10 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `SAIDO` | SKIP | 60 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | graphics.md:234 unlabelled |
| `CGACT` | `SIZE3` | PART | 2 | four-leaf, eroge | graphics.md:234 unlabelled |
| `CGACT` | `SIZE4` | PART | 29 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CGACT` | `SIZE5` | PART | 15 | fraternite, neko-nin, drapri | none |
| `CGACT` | `TEXCOPY` | SKIP | 4 | neko-nin, drapri | none |
| `CGACT` | `TEXSSCOPY` | SKIP | 2 | neko-nin, drapri | none |
| `CGINFO` | `COLOR` | FIXED | 66 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CLIPACT` | `SET` | STOP | 8 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `CLIPACT` | `TEXT` | STOP | 8 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `DEBUGLIST` | `ADD` | SKIP | 47 | neko-nin, drapri | none |
| `DEBUGLIST` | `STR` | SKIP | 47 | neko-nin, drapri | none |
| `DIALOG` | `DEFSTR` | SKIP | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `DIALOG` | `INPUT` | STOP | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:341 unlabelled |
| `DIALOG` | `LETSTR` | STOP | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `END` | `RESTART` | PART | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `ERROR` | `COM_CG` | SKIP | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `BMP` | SKIP | 2 | neko-nin, drapri | none |
| `FILEACT` | `CGCASH` | SKIP | 43 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `COPY` | SKIP | 14 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `CREATE` | SKIP | 18 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `DELETE` | SKIP | 141 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `EXEC` | SKIP | 34 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `FILE` | SKIP | 281 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `FILE2` | SKIP | 14 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `FOLDER` | SKIP | 18 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `ID` | SKIP | 19 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `JPG` | SKIP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `NO` | SKIP | 1 | eroge | none |
| `FILEACT` | `PARAM` | SKIP | 24 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `PNG` | SKIP | 9 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FILEACT` | `SOUNDCASH` | SKIP | 30 | euphoria, erewhon, maggot, fraternite, sacrifice | none |
| `FILEINFO` | `RELATION` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FLASH` | `FILE` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FLASH` | `PLAY` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FLASHINFO` | `LET` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FLASHINFO` | `PLAY` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONT` | `BNO` | SKIP | 171 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONT` | `ROTATION` | SKIP | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `COLOR` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `COLOR2` | FIXED | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `LANG` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `LET` | FIXED | 70 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `NAME` | FIXED | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `NO` | FIXED | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `NUM` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `SIZE` | FIXED | 1 | four-leaf | none |
| `FONTINFO` | `SX` | FIXED | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FONTINFO` | `SY` | FIXED | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FPS` | `SET` | SKIP | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `FPS` | `SKIP` | SKIP | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `INPUT` | `PAD` | PART | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `LOAD` | `DNO` | FIXED | 3189 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `LOAD` | `FILE` | FIXED | 2041 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `LOAD` | `G_FLT2` | FIXED | 3 | erewhon, maggot, sacrifice | none |
| `LOAD` | `G_FLT3` | FIXED | 6 | erewhon, maggot, sacrifice | none |
| `LOAD` | `G_INT2` | FIXED | 3 | erewhon, maggot, sacrifice | none |
| `LOAD` | `G_INT3` | FIXED | 6 | erewhon, maggot, sacrifice | none |
| `LOAD` | `G_STR2` | FIXED | 3 | erewhon, maggot, sacrifice | none |
| `LOAD` | `G_STR3` | FIXED | 6 | erewhon, maggot, sacrifice | none |
| `LOAD` | `ID` | FIXED | 23 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `LOAD` | `LET` | FIXED | 3139 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `LOAD` | `MEM` | FIXED | 1148 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `LOAD` | `NO` | FIXED | 2 | four-leaf, eroge | none |
| `MATH` | `RND` | PART | 29 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:260 inferred |
| `MATH3D` | `FLT` | SKIP | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MATH3D` | `INT` | SKIP | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENU` | `A` | SKIP | 98 | four-leaf, eroge | none |
| `MENU` | `CODE` | SKIP | 40 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENU` | `ID` | SKIP | 167 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENU` | `NAME` | SKIP | 69 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENU` | `Z` | SKIP | 62 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENUINFO` | `A` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENUINFO` | `ID` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MENUINFO` | `LET` | FIXED | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOUSE` | `HX` | SKIP | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOUSE` | `HY` | SKIP | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOUSE` | `ID` | SKIP | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIE` | `FILE` | SKIP | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIE` | `PLAY` | SKIP | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIE` | `SX` | SKIP | 25 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIE` | `SY` | SKIP | 25 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIE` | `VOLUME` | SKIP | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIE` | `X` | SKIP | 21 | erewhon, maggot, fraternite, neko-nin, sacrifice | none |
| `MOVIE` | `Y` | SKIP | 21 | erewhon, maggot, fraternite, neko-nin, sacrifice | none |
| `MOVIEINFO` | `CODEC` | FIXED | 19 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIEINFO` | `LET` | FIXED | 50 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `MOVIEINFO` | `PLAY` | FIXED | 31 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `PRODUCT` | `COM` | PART | 116 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:328 observed |
| `PRODUCT` | `LET` | PART | 45 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:361 unlabelled |
| `PRODUCT` | `PINT` | PART | 25 | eroge, erewhon, maggot, neko-nin, drapri, sacrifice | none |
| `PRODUCT` | `PINT2` | PART | 23 | eroge, erewhon, maggot, neko-nin, drapri, sacrifice | none |
| `PRODUCT` | `PINT3` | PART | 2 | neko-nin, drapri | none |
| `PRODUCT` | `PSTR` | PART | 44 | eroge, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `PRODUCT` | `PSTR2` | PART | 6 | neko-nin, drapri | none |
| `SAVE` | `DNO` | SKIP | 1978 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SAVE` | `FILE` | SKIP | 66 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SAVE` | `G_FLT2` | SKIP | 3 | erewhon, maggot, sacrifice | none |
| `SAVE` | `G_FLT3` | SKIP | 3 | erewhon, maggot, sacrifice | none |
| `SAVE` | `G_INT2` | SKIP | 3 | erewhon, maggot, sacrifice | none |
| `SAVE` | `G_INT3` | SKIP | 3 | erewhon, maggot, sacrifice | none |
| `SAVE` | `G_STR2` | SKIP | 3 | erewhon, maggot, sacrifice | none |
| `SAVE` | `G_STR3` | SKIP | 3 | erewhon, maggot, sacrifice | none |
| `SAVE` | `ID` | SKIP | 11 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SAVE` | `MEM` | SKIP | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SAVE` | `SET` | SKIP | 1949 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `E` | SKIP | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `END` | SKIP | 15 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `FADE` | SKIP | 121 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `FILE` | SKIP | 149 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `ID` | SKIP | 596 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `LOOP` | SKIP | 79 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `NO` | SKIP | 65 | four-leaf, eroge | none |
| `SOUND` | `PAN` | SKIP | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `PAUSE` | SKIP | 26 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `PITCH` | SKIP | 11 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `PLAY` | SKIP | 238 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `RESTART` | SKIP | 13 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `START` | SKIP | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUND` | `VOLUME` | SKIP | 234 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDEND` | `ID` | SKIP | 46 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDEND` | `NO` | SKIP | 5 | four-leaf, eroge | none |
| `SOUNDINFO` | `CODEC` | FIXED | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `DATALEFT` | FIXED | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `DATARIGHT` | FIXED | 12 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `ID` | FIXED | 164 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `LET` | FIXED | 164 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `NO` | FIXED | 9 | four-leaf, eroge | none |
| `SOUNDINFO` | `PLAY` | FIXED | 81 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `TIME` | FIXED | 30 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SOUNDINFO` | `TOTALTIME` | FIXED | 23 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `SYSTEMINFO` | `TEXTNUM` | FIXED | 11 | erewhon, maggot, fraternite, sacrifice | vm.md:341 unlabelled |
| `TASK` | `#` | PART | 17 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TASK` | `E` | PART | 36 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:75 derived |
| `TASK` | `ID` | PART | 47 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:75 derived |
| `TASK` | `RESTART` | PART | 11 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:75 derived |
| `TASK` | `SCRIPTPOS` | STOP | 12 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, sacrifice | none |
| `TASK` | `TINT` | PART | 13 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TASK` | `TINT2` | PART | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TASK` | `TINT3` | PART | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TASK` | `TINT4` | PART | 6 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TASK` | `Z` | PART | 21 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:75 derived |
| `TASKINFO` | `NEXTVOICE` | FIXED | 16 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:341 unlabelled |
| `TASKINFO` | `SCRIPTPOS` | FIXED | 21 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, sacrifice | vm.md:341 unlabelled |
| `TASKINFO` | `TEXTLINE` | FIXED | 18 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:341 unlabelled |
| `TEXT` | `CLEAR` | PART | 9 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | graphics.md:234 unlabelled |
| `TEXT` | `OUTPUTMODE` | SKIP | 6 | four-leaf, eroge, euphoria, erewhon, maggot, fraternite | graphics.md:234 unlabelled |
| `TEXT` | `RETURN` | SKIP | 1 | four-leaf | none |
| `TRAY` | `E` | STOP | 16 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TRAY` | `ID` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TRAY` | `MENUID` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `TRAY` | `NAME` | STOP | 8 | eroge, euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `VARINFO` | `NO2` | DROP | 4 | neko-nin, drapri | none |
| `VARINFO` | `STRFIRST` | DROP | 4 | neko-nin, drapri | none |
| `WINDOW` | `MENUID` | SKIP | 2 | four-leaf, eroge | none |
| `YMV` | `FILE` | SKIP | 9 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMV` | `FRAME` | SKIP | 16 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMV` | `ID` | SKIP | 25 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMVEND` | `ID` | SKIP | 8 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMVINFO` | `FPS` | FIXED | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | vm.md:341 unlabelled |
| `YMVINFO` | `ID` | FIXED | 24 | erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMVINFO` | `LET` | FIXED | 28 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMVINFO` | `NUM` | FIXED | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMVINFO` | `SX` | FIXED | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |
| `YMVINFO` | `SY` | FIXED | 7 | euphoria, erewhon, maggot, fraternite, neko-nin, drapri, sacrifice | none |

## READ operands without a documentation paragraph

No paragraph in `docs/formats` names both the command and the operand, so the rule the code follows has no recorded basis there. Call registers (`PINT`, `RSTR` and so on) are omitted.

- `CG`: `TNO`
- `CGACT`: `BOTTOM`, `COPY`, `COPY2`, `IDNO`, `LEFT`, `MERGE`, `MERGE2`, `NO2`, `NO3`, `RECTPAINT`, `RECTPAINT2`, `RECTPAINT3`, `RESIZE`, `REVERSE`, `RIGHT`, `SETSTR`, `SIZE`, `SIZE2`, `SWAP`, `SWAP2`, `TOP`, `X2`, `Y2`
- `CGEND`: `ID`, `IDNO`, `NO`
- `DIALOG`: `CAPTION`, `OKCANCEL`, `STR`, `YESNO`, `YESNOCANCEL`
- `FILEINFO`: `CGFILE`, `EXIST`, `FILE`, `LET`
- `FLT`: `SET`
- `FONT`: `ANTIALIASING`, `BOLD`, `COLOR`, `COLOR2`, `DRAWMODE`, `GRADATION`, `NAME`, `SIZE`, `SX`, `SY`
- `GO`: `#`
- `IFBREAK`: `LV`
- `IFCONTINUE`: `LV`
- `INPUT`: `KEY`
- `INT`: `SET`
- `LABELINFO`: `#`, `EXIST`, `LET`
- `LOOPBREAK`: `LV`
- `MATH`: `ATAN2`, `COS`, `LET`, `POW`, `SET`, `SET2`, `SIN`, `SQRT`
- `MOUSE`: `CURSOR`
- `STR`: `SET`
- `SYSTEM`: `SCREENSAVER`
- `SYSTEMINFO`: `LET`, `NO`
- `TASKINFO`: `EXIST`, `LET`
- `VARACT`: `G_FLT3`, `G_INT3`, `G_STR3`, `INIT`, `LENGTH`, `LET`, `LOWER`, `LOWER2`, `POS`, `SET`, `UPPER`, `UPPER2`
- `VARINFO`: `LENGTH`, `LET`, `NO`, `SEARCH`, `SET`, `SJISCODE`, `STR`
- `WINDOW`: `ACTIVE`, `CAPTION`, `CLOSEMODE`, `FLASH`, `FLASHTIME`, `MINMODE`
- `WINDOWINFO`: `ACTIVE`, `CAPTION`, `DISPLAYNO`, `EXIST`, `FULLSCREEN2`, `LET`, `WSX`, `WSY`, `X`, `Y`

## Engine variables

This section treats global slots below 1000 as engine variables. That boundary is inferred, not traced. A slot is supplied when the VM or the desktop host computes it. The others keep their `YSVR` value or whatever a script stored, and nothing is reported.

| YSTB | Slots referenced | Supplied | Not supplied | Not supplied: slot (references) |
|---:|---:|---:|---:|---|
| 247 | 155 | 149 | 6 | @0 (5) @9 (1) @10 (1) @11 (3) @59 (1) @67 (65) |
| 290 | 176 | 167 | 9 | @0 (14) @9 (1) @10 (3) @11 (22) $50 (1) $51 (1) $52 (20) @61 (1) @69 (95) |
| 481 | 177 | 161 | 16 | @0 (42) @9 (3) @10 (23) @11 (230) @49 (3) @67 (3) @70 (6) $104 (3) $105 (3) $106 (3) $107 (6) @112 (9) @113 (84) @120 (6) @121 (6) @132 (24) |
| 500 | 160 | 148 | 12 | @0 (14) @9 (1) @10 (7) @11 (57) @42 (1) $56 (1) $57 (123) @61 (19) @68 (2) @69 (1) @72 (1) @80 (8) |
| 555 | 192 | 170 | 22 | @0 (42) @9 (3) @10 (23) @11 (334) @49 (1) @67 (3) @70 (3) $103 (14) $104 (7) $105 (3) $106 (3) $107 (6) @112 (9) @113 (138) @120 (6) @121 (6) @132 (24) @276 (1) @277 (1) @278 (1) @279 (1) @280 (10) |

## Not inventoried yet

- Inline controls inside `WORD` text, including Ruby.
- Expression operators and tokens.
- The meaning of each `CG MODE`, `PRODUCT COM` and `CGACT TEXT SET` value.
- Media formats (sound, movies, `YMV`) and the save file format.
- Which test covers which row, and which rule each READ row follows.
- Menus, configuration screens and endings as a player meets them.
- The 50 declared commands that no sample uses.
