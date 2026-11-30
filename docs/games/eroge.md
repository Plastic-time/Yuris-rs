# えろげー！～Hもゲームも開発三昧～

2010 Japanese download release. We verified archive listing, extraction and script disassembly on this build.

## YPF archives

All 7 archives, with 14,149 entries in total, can be listed and extracted. The name, size and extracted SHA-256 of 322 entries match MeguLit.

MeguLit reads `pac/cg.ypf`, `pac/cgsys.ypf`, `pac/se.ypf`, `pac/sn.ypf`, `pac/st.ypf` and `pac/vo.ypf` as empty. We read their indexes and payloads with a separate implementation, and all 13,827 extracted hashes match.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bn.ypf` | 3571928 | e061674ab9737820ff7a97cb1a2bad56ddfcb437b98a42b26f2fa0fd6c398eed | 290 | 322 |
| `pac/cg.ypf` | 1328427130 | ed1a7697045c2471036ae3e5ea64e5bc673910ee0db407f0a4d95cfb4dfb53b8 | 290 | 3536 |
| `pac/cgsys.ypf` | 9447511 | e837dc816f94b1604f25fb77fe336ee1fdc6e51dbda566604b6fb150152de7b9 | 290 | 831 |
| `pac/se.ypf` | 5081625 | fa4577624d6349048a9119bb242dc29dece359cf206ac2950b3c6d96a4f15511 | 290 | 157 |
| `pac/sn.ypf` | 30869553 | 8749e0fd3b1870953974b2e299e794b4ed0d1bfb8ec1f32d09e56eea1e6f238e | 290 | 18 |
| `pac/st.ypf` | 346297712 | 93fc8b92dd78660a31c447e32fc76ace6dfedbf5d40be979100ab33f9ac5a64c | 290 | 1228 |
| `pac/vo.ypf` | 729725951 | c523b90b8410f8e449b822d1706d7f6a1c1d31b916a7ecbc08bca1e3d7c9513d | 290 | 8057 |

### Other files with a .ypf extension

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/ed01.ypf` | 71358424 | 96dd34f2988b1987728266f18feb440cfe2711dc3fea2935cac7a8c783a9fdc0 | MPEG program stream |
| `pac/ed02.ypf` | 72143936 | 20272cc3e3e1e1ff8decd7d8195d73ad4f0c13a2ff8038d1e31d7e72488ba9ba | MPEG program stream |
| `pac/op.ypf` | 79048708 | 21ea71604bdae5b20ae6262fb0daa5cf8cea0be63cab56088b370f2483d4fef4 | MPEG program stream |

## YBN scripts

`pac/bn.ypf` contains 315 YSTB version 290 files and seven companion tables. The parser and the CLI both find 143,065 instructions.
MeguLit's script reader returns no instruction lists for version 290. A separate interleaved decoder matches every instruction count and all 27,331 raw WORD records.
