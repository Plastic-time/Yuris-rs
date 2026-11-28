# Maggot baits

2015 Japanese retail disc. Archive listing, extraction and script disassembly were verified on this build.

## YPF archives

Listed and extracted 9 archives with 17,083 entries. The names, sizes and extracted SHA-256 values for 17,083 entries match MeguLit.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bn.ypf` | 3492393 | 189cd97621a53f8f6f3d07d992e8b28a48fd256122fbeed409f87f88e1249f25 | 490 | 341 |
| `pac/cg.ypf` | 353493806 | 309ae1de50256d5a677e591503afbba11edd9a6f30fae0d451fa71d7299a9dc7 | 490 | 979 |
| `pac/cgsys.ypf` | 14442023 | ccafa07ad039f54ddbab991bbdc82c03a52d8e23e32751d175eea7da6550a446 | 490 | 2077 |
| `pac/ev.ypf` | 1884044443 | 67a4d7ebd9521b7b1f065a0c8347984460cc786ab98c76a895f5f8b3d914cd9a | 490 | 2192 |
| `pac/ev2.ypf` | 301626421 | 61bc8bc3d236309efc1868b63f812b0ca841305efaa74d469da4f06734056a9c | 490 | 306 |
| `pac/se.ypf` | 6354154 | 679c97b506312f504335c115099a491934de7bba5e0d49da239d8cd76814a8be | 490 | 143 |
| `pac/sn.ypf` | 105088539 | 173927cf52b105d9948d25b853aa4ee9cb82678c7e026429cb05f30211a24709 | 490 | 50 |
| `pac/vo.ypf` | 613166021 | daa7838ecb895e0567c363180ed941e5d5629559353312fca73f38e96b61bf50 | 490 | 5835 |
| `pac/vof.ypf` | 298575764 | 1b616dd65e53735fb3c6945dd2eb6569180b3a027e629609c9f2dbf0ee1b80f7 | 490 | 5160 |

### Other files with a .ypf suffix

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/ed_A.ypf` | 156076036 | 165e7a42b7955c03d2e5230d891678080eace1316bf7b01d25575cf73d1d4a30 | MPEG program stream |
| `pac/ed_B.ypf` | 123910148 | cdd2221cd5b0286be877a0a38e16a95561fc2f2f820e537faf7728c000b92571 | MPEG program stream |
| `pac/ed_bad.ypf` | 71946244 | 05cff44c6ec71cf860e21591b1d385ac12c16bad0d78b7ee68030951c3e32a1b | MPEG program stream |
| `pac/op.ypf` | 251367428 | 40b9f0a46495565db4c4ab9178b5b9c603c01d9378bf903912d10ceb66babbbc | MPEG program stream |
| `pac/update1.ypf` | 1 | 4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a | One-byte placeholder |
| `pac/update2.ypf` | 1 | 4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a | One-byte placeholder |
| `pac/update3.ypf` | 1 | 4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7cce23c7785459a | One-byte placeholder |

## YBN scripts

`pac/bn.ypf` contains 334 YSTB version 481 files and seven companion tables. The parser and CLI agree on 132,987 instructions.
The byte comparison against MeguLit `words` matched 18,988 of 18,988 WORD records.

The following files have an empty argument section. MeguLit returns zero instructions for each. Their headers and the CLI give the counts below.

| Script | Instructions |
| --- | ---: |
| `yst00123.ybn` | 2 |
| `yst00150.ybn` | 2 |
