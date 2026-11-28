# フラテルニテ HDリマスター

2019 Japanese HD release. Archive listing, extraction and script disassembly were verified on this build.

## YPF archives

Listed and extracted 9 archives with 21,595 entries. The names, sizes and extracted SHA-256 values for 21,595 entries match MeguLit.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bn.ypf` | 3091522 | e46c0f1e4d2fb3b7663b0e15c6d373c696b646250d64d1f9e7d669fa0305800f | 490 | 322 |
| `pac/cg.ypf` | 1085443786 | dd376647a109464df68827e14fba0640189decfcb8cee972f1fbb622ec0719c6 | 490 | 998 |
| `pac/cgsys.ypf` | 21383008 | 3fc40cae9b80e82621b3b8827daf8544eb4ab8f7a3d5171154e503530a5ae4f7 | 490 | 1483 |
| `pac/ev1.ypf` | 1859832070 | 6b5b3c1668781e84445a9c56ddfc7f1f33225621ff6c06e0b001c026ed58ee37 | 490 | 714 |
| `pac/ev2.ypf` | 1659429451 | 5335248c531d55d208226bed14b0c155e7859f7b73bfc9362ed414676da97537 | 490 | 664 |
| `pac/se.ypf` | 10921141 | 7d0200ea76e7dc1ac53ceb1cdefb2fc4ee382f28110814d0e11498a77842b11d | 490 | 179 |
| `pac/sn.ypf` | 73223508 | 299ee6c6a7396626ae6e859d9cbe040b1eb4654495f800838e968b4eb3dfafaf | 490 | 32 |
| `pac/vo.ypf` | 706482418 | 95ea9e89e2e57875e87b3c02c004eddd550eaaa24b821b045177a8850311c152 | 490 | 8780 |
| `pac/vof.ypf` | 469908718 | d0ad709170a65f725be1d7ac50a43b18ae81c1dbfaf349d2c02d3e571df94793 | 490 | 8423 |

### Other files with a .ypf suffix

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/ed01.ypf` | 303415300 | 2ea1be00fc5aa4dc305df0c5431b16c1bc00e50a71b83164edba0ef874442d7b | MPEG program stream |
| `pac/ed02.ypf` | 273608708 | 70882d8df7799631ea3dbcab45a98ca834cf355c880edfb5b5757a0403d02806 | MPEG program stream |
| `pac/ed03.ypf` | 254801924 | 9b489f7c2d7a45d381fe88b3de50cc9cf19f9739456d1286d81e1b1a8ef49c17 | MPEG program stream |
| `pac/ed04.ypf` | 488777732 | b23931a848b73382963c1098e0efcb391061075864df5dd72570d64cd51de197 | MPEG program stream |
| `pac/op.ypf` | 302729220 | eeb49767126ab0c82c9455576ff4a5ef888c575e53fcfa6b3e4cbd92191c5a35 | MPEG program stream |
| `pac/pv.ypf` | 109017092 | f46c95392b633981478f150da50f59c216b41e56b2ff43cc08584e269270ec40 | MPEG program stream |

## YBN scripts

`pac/bn.ypf` contains 315 YSTB version 481 files and seven companion tables. The parser and CLI agree on 128,877 instructions.
The byte comparison against MeguLit `words` matched 23,214 of 23,214 WORD records.

The following files have an empty argument section. MeguLit returns zero instructions for each. Their headers and the CLI give the counts below.

| Script | Instructions |
| --- | ---: |
| `yst00123.ybn` | 1 |
| `yst00144.ybn` | 2 |
