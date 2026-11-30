# Four-leaf

2007 Japanese retail disc. We verified archive listing, extraction and script disassembly on this build.

## YPF archives

All 5 archives, with 920 entries in total, can be listed and extracted. The name, size and extracted SHA-256 of every entry match MeguLit.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bgm.ypf` | 50187308 | 8aa21365fb2fee762a1a420a5dc7a624c76d6f545a8a0bd83e1f3a2c605109bb | 247 | 16 |
| `pac/cg.ypf` | 41424755 | aa33ea8e0062560490cfb660f19f985f1a64adb4a1ed7c28045801bbf22c3c93 | 247 | 388 |
| `pac/se.ypf` | 1747027 | a6b51820f68ddf71edb561a137393c2096fd0ea1db6e305217ff50c502006db2 | 247 | 9 |
| `pac/voice.ypf` | 199574404 | b40bad0eb88f8b3714e1a5c574deb1608b78f1c9db320c7e8c645d7cac56304a | 247 | 402 |
| `pac/ysbin.ypf` | 543232 | a8ef6171555abc28d9e75a1b70d09566f3e36f4cfe3af418ba6b36be76a17944 | 247 | 105 |

## YBN scripts

`pac/ysbin.ypf` contains 98 YSTB version 247 files and seven companion tables. The parser and the CLI both find 21,474 instructions.
MeguLit's script reader returns no instruction lists for version 247. A separate interleaved decoder matches every instruction count and all 1,802 raw WORD records.
