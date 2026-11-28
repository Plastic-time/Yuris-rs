# SACRIFICE VILLAINS

2023 Japanese retail disc. Archive listing, extraction and script disassembly were verified on this build.

## YPF archives

Listed and extracted 7 archives with 24,864 entries. The names, sizes and extracted SHA-256 values for 280 entries match MeguLit.

MeguLit returned an empty archive result for `pac/cg.ypf`, `pac/cgsys.ypf`, `pac/se.ypf`, `pac/sn.ypf`, `pac/vo.ypf`, `pac/vof.ypf`. An independent reading of their indexes and payloads matched all 24,584 extracted hashes.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bn.ypf` | 2892460 | 7733ba4c00b8885bb609d2290aea4ac371b15bee617d54adfc9848635d4b2412 | 500 | 280 |
| `pac/cg.ypf` | 3124264763 | af638cf4ad4f5965d24cf809898bb902b1bbb44fe7543816e518d49ba3e02ee0 | 500 | 9353 |
| `pac/cgsys.ypf` | 20409533 | 80069c6ec064ee394c34f01d85facf1be4bc55277f5bd4c286485e0ea3cc1b96 | 500 | 1185 |
| `pac/se.ypf` | 6549667 | 5b6555bd5746c1427eba54653c5f4f399876d75c50fcde476fbe9b6e37b772f7 | 500 | 103 |
| `pac/sn.ypf` | 44085913 | a08427e37af56e78ec45974a8b1e6ff894a336c4fee1b73cba054b7f68421826 | 500 | 24 |
| `pac/vo.ypf` | 650287955 | def718d799dd287572eb88e36ee74da74a50058bfefbf0e8c4090c7520066acb | 500 | 7103 |
| `pac/vof.ypf` | 447544071 | d6951d098821ac40a62956b80b816eeb3c50b402d32066523b65a9c9c41760c6 | 500 | 6816 |

### Other files with a .ypf suffix

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/op.ypf` | 117566235 | 1e3326e2cd469074c45333c9372be3a3473b99c79f1f11c21f25a75ad50260da | ASF media |
| `pac/SV_NOMAL_ED.ypf` | 18566041 | 5fed6f248900dda0f7236429263d9f7750b6b6a300d44ca2ad259e019fb0bbf4 | ASF media |
| `pac/SV_TRUE_ED.ypf` | 151150973 | 38fce5545a018c01f439b0a93b8584e02e537303a33d55abb54ced87d5f1d34f | ASF media |

## YBN scripts

`pac/bn.ypf` contains 273 YSTB version 555 files and seven companion tables. The parser and CLI agree on 117,797 instructions.
The byte comparison against MeguLit `words` matched 19,512 of 19,512 WORD records.

The following files have an empty argument section. MeguLit returns zero instructions for each. Their headers and the CLI give the counts below.

| Script | Instructions |
| --- | ---: |
| `yst00137.ybn` | 2 |
| `yst00166.ybn` | 2 |
| `yst00172.ybn` | 2 |
