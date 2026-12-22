# 竜姫ぐーたらいふ

2020 Japanese download release. We verified archive listing, extraction and script disassembly on this build.

## Runtime comparison

With a fixed clock and the same recorded input, the first 2600 selected dialogue
pauses from startup match the original engine in script position and frame/time.
Four sampled text fields, 17 sampled integer fields and a 256-by-256 integer
matrix also match at every selected pause. The opening movie plays between
pauses 1661 and 1662. Its video and sound have not been compared, but the
pauses after it still line up. The first choice follows pause 2541. The
comparison picks its first option and continues for 59 more pauses. Separate
replays of each option also match: 32 frames of the choice screen in state and
RGB, and the four pauses after the choice.

Frames have been compared at all 2600 pauses. Of these, 2587 match exactly in
RGB. Pause 212 has ten pixels, and pauses 401 and 410 one pixel each, that
differ by one level in a channel. Pause 1504 has 159 such pixels, all in one
column of the background, and pauses 1645 to 1651 share one at the left edge.
Pause 1907 has one near the bottom-right corner, and pause 2400 has 18 in one
column at the top edge. The cause of these differences is unconfirmed.

This engine's frame is the canvas it holds just before waiting for input. The
original's is the frame it returned. That the two are taken at the same moment
has not been confirmed. Two separate runs of this engine kept byte-identical
frames and pause records at all 2600 pauses. Complete layer state and device
audio have not been compared at these pauses.

Both engines also loaded an autosave written by the original at the 352nd
pause and continued to pause 2700. They picked the first option at the
intervening choice. At pauses 2585–2700, the script position, timing, four
sampled text fields, 17 sampled integer fields and the integer matrix match.
All 116 sampled frames match pixel for pixel. Script positions and text at
pauses 2585–2600 also match continuous play from startup.

Later continuations load saves written by the original engine: one at the
first choice, another that resumes at pause 2880, and ordinary saves made at
the end of later segments, from pause 3421 on. These runs reach pause 5355, the
last one before the ending of this route. Together, the save continuations cover
every selected pause from 2585 to 5355: 2771 pauses with matching script position,
timing, four sampled text fields, 17 sampled integer fields and the integer
matrix. Of their frames, 2759 match exactly in RGB. The other 12 are approximate
matches: pauses 2832, 4448, 4471–4479 and 4518. One pixel differs in each, by at
most one level per channel. An approximate match requires
all sampled state to agree and allows at most 159 differing pixels, with each
channel off by at most one level. Overlapping continuations agree in script
position and text. Capture phases, complete layer state and device audio remain
unverified.

The autosave that both engines write in the range from 3579 to 3782 holds the same
195 records, thumbnail included. Only the save time differs.

The original continued from pause 5203 past pause 5355, through the ending song and
back to the title screen. The VM replayed the same input. Both removed
`save50001.sd` and left the same set of save files. Decoded, the system files with
the read text and the voice settings are equal, and so is `save70000.sd`. The new
autosave `save40001.sd` differs only in its save time. Both made the same 116 buffer
creations, 108 `Play` calls and 106 `Stop` calls, each kind in the same order. All
creations and 107 `Play` calls fall on the same millisecond. Most stops after a
fade-out come one or two frames later in the VM. The original's sound worker is a
separate thread that polls every 20 ms, so the offset probably depends on its phase.
Frames after pause 5355 have not been compared.

The explicit 555 `number` conversion now preserves hexadecimal color arguments.
This restores the sepia backgrounds at pauses 3474 and 3475. The continuous
original/VM run from pause 3421 to 3484 confirms both backgrounds. All 64
sampled frames match exactly in RGB, and their sampled state agrees.

A save made by either engine at the 352nd pause loads in the other, and the
next 21 pauses match. The same holds for an ordinary save made after the first
choice. The choice autosave written by the engine has the same thumbnail pixels
as the original's.

The original also reads this engine's `save20001.sd` through its `選択肢` load
page. The 32 recorded choice frames match in RGB. Selecting the second option
gives four more pauses that match in sampled state and RGB.

The original reads this engine's `save30002.sd` when copied unchanged to
`save50001.sd` for the title screen's CONTINUE reader. All 32 recorded choice
frames and six UI captures match in RGB. Selecting the first option gives four
more pauses that match in sampled state and RGB. Loading `save30002.sd` under
its own name from the original's own load page has not been verified.

The engine also reads the original's `save30002.sd` when copied unchanged to
`save50001.sd`. A separate run of the original provides the comparison: four
sampled states and dialogue frames, 32 choice frames, and six UI captures match.

Starting on a save folder written by the original, the
engine rewrites `kidoku.sd` with the same six records as the original, so read
flags survive a restart.

## YPF archives

All 9 archives, with 16,416 entries in total, can be listed and extracted. The name, size and extracted SHA-256 of 299 entries match MeguLit.

MeguLit reads `pac/bgm.ypf`, `pac/cg.ypf`, `pac/cgsys.ypf`, `pac/sc.ypf`, `pac/se.ypf`, `pac/sse.ypf`, `pac/svo.ypf` and `pac/vo.ypf` as empty. We read their indexes and payloads with a separate implementation, and all 16,117 extracted hashes match.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bgm.ypf` | 38018830 | 77cccf2e43119fb8441ad20f6549d493558ff52e13a0bf067211273b330801bf | 500 | 25 |
| `pac/bn.ypf` | 1422518 | 8734e27d462647168af620b7ae9c6176359033582daa98913565f048a65152e8 | 500 | 299 |
| `pac/cg.ypf` | 1798067030 | eff5f2a4abb5da047d03fc52dad73d1b3831de78d736687da6aee99a7828aac1 | 500 | 10582 |
| `pac/cgsys.ypf` | 13577488 | cb11908d580a8e70bc9da9605034f16bf491edbde21fa15ca87efa92ea33e6d7 | 500 | 933 |
| `pac/sc.ypf` | 255179 | c056e3d7f86a71cdb7861f66056a29cd4fdb55298e7f0dcbf52ef0b6ca97d949 | 500 | 37 |
| `pac/se.ypf` | 36311703 | 73984a7ff3bb8a913c1857bd4d225ae90d412f205e0eec636779751515a2578d | 500 | 745 |
| `pac/sse.ypf` | 41261 | 73ca63891623cef3981870e9c5f4ecb8fc6721763ff8e616c6854b2813fedbcb | 500 | 6 |
| `pac/svo.ypf` | 4323041 | f3f737ab423c43b23d4a9396410d84cbf31762318b19d08dbaed8b8f06984c49 | 500 | 216 |
| `pac/vo.ypf` | 175398545 | ac6ac60944dd5b867c45cf62bb7d83b4f85698ca1af3dd69f942487d7c338184 | 500 | 3573 |

### Other files with a .ypf extension

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/op.ypf` | 114598119 | 2445f0510b0cc3dc56fef1c169e3557a014648133aeff95a05f103334642d91b | ASF media |

## YBN scripts

`pac/bn.ypf` contains 292 YSTB version 555 files and seven companion tables. The parser and the CLI both find 81,105 instructions.
Neither reader finds any raw WORD records in this build.

The files below have an empty argument section. MeguLit finds no instructions in them, while their headers and the CLI agree on these counts.

| Script | Instructions |
| --- | ---: |
| `yst00067.ybn` | 3 |
| `yst00073.ybn` | 1 |
| `yst00074.ybn` | 1 |
| `yst00075.ybn` | 1 |
| `yst00076.ybn` | 1 |
| `yst00077.ybn` | 1 |
| `yst00107.ybn` | 1 |
| `yst00122.ybn` | 2 |
| `yst00197.ybn` | 2 |
| `yst00271.ybn` | 2 |
| `yst00278.ybn` | 2 |
| `yst00279.ybn` | 2 |
