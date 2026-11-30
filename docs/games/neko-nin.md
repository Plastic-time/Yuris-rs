# 猫忍えくすはーと

2017 Japanese retail disc. We verified archive listing, extraction and script disassembly on this build.

## YPF archives

All 11 archives, with 13,357 entries in total, can be listed and extracted. The name, size and extracted SHA-256 of 356 entries match MeguLit.

MeguLit reads `pac/cg.ypf`, `pac/cgsys.ypf`, `pac/fc.ypf`, `pac/sc.ypf`, `pac/se.ypf`, `pac/sn.ypf`, `pac/st.ypf`, `pac/sysse.ypf`, `pac/sysvoice.ypf` and `pac/vo.ypf` as empty. We read their indexes and payloads with a separate implementation, and all 13,001 extracted hashes match.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bn.ypf` | 1701042 | b883dd83e6c2ccccb3c8a2b703b90dff324246dbb8909fb72b313d82b78e0c07 | 500 | 356 |
| `pac/cg.ypf` | 782112815 | 2259f9cfe73c6e41f50abbf66942c3f969137c1a741c1039a7dfa24de1db5c03 | 500 | 364 |
| `pac/cgsys.ypf` | 10180936 | 037d554a213dae54a68eb4c5433ef02bcfe13fbc150fdad8c8ce5a9e669f6a15 | 500 | 676 |
| `pac/fc.ypf` | 11152205 | 745384822cbcde847140c13d7f2f2e857277b42a3486c281b6cc5d71c63a3927 | 500 | 1288 |
| `pac/sc.ypf` | 191753 | b5778fc69ed7abf06c074de952a987fc9ca31eaab23962f6aaa2ba58d1c8d3b4 | 500 | 22 |
| `pac/se.ypf` | 28266417 | 04614b23b9a1dc35db4d74809928f68a7c11490fdb65f7854f0fa9c69b5d6034 | 500 | 684 |
| `pac/sn.ypf` | 36850717 | 3368d370dfc367e1b20dac512ee4378966b8c04e8ad6d56ab1ae5e8ba2f02e83 | 500 | 17 |
| `pac/st.ypf` | 314010876 | 0985816982b0afc00d46935faf9ffeb8c34e42f9d50ca2844487282b8039406b | 500 | 6830 |
| `pac/sysse.ypf` | 59819 | 3df6e9a0a9da800dc7b1624a29e314b87b78effd79528cd64d03731614348923 | 500 | 8 |
| `pac/sysvoice.ypf` | 9333232 | aba7384deaa8ee7c210ce87564fd83c5be16b27223e8177fccbd1d571e79014e | 500 | 342 |
| `pac/vo.ypf` | 149915878 | 876d702722c943b0a44693ed81ee545e594b62104f99c960da138d3c58f14ba1 | 500 | 2770 |

### Other files with a .ypf extension

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/op.ypf` | 179859460 | 43b3caade37a189de780e8dfcb7e4fe45d6bb73f53e1de5f9509fdbc460b1632 | MPEG program stream |

## YBN scripts

`pac/bn.ypf` contains 349 YSTB version 555 files and seven companion tables. The parser and the CLI both find 102,342 instructions.
Neither reader finds any raw WORD records in this build.

The files below have an empty argument section. MeguLit finds no instructions in them, while their headers and the CLI agree on these counts.

| Script | Instructions |
| --- | ---: |
| `yst00066.ybn` | 3 |
| `yst00071.ybn` | 1 |
| `yst00072.ybn` | 1 |
| `yst00073.ybn` | 1 |
| `yst00074.ybn` | 1 |
| `yst00075.ybn` | 1 |
| `yst00182.ybn` | 2 |
| `yst00259.ybn` | 2 |
| `yst00291.ybn` | 1 |
| `yst00302.ybn` | 2 |
| `yst00337.ybn` | 1 |
| `yst00342.ybn` | 2 |
| `yst00343.ybn` | 2 |
| `yst00344.ybn` | 2 |
