# euphoria

2011 Japanese retail disc. We verified archive listing, extraction and script disassembly on this build.

## YPF archives

All 7 archives, with 15,609 entries in total, can be listed and extracted. The name, size and extracted SHA-256 of every entry match MeguLit.

| Archive | Bytes | SHA-256 | YPF version | Entries |
| --- | ---: | --- | ---: | ---: |
| `pac/bn.ypf` | 4032484 | 9909e162249f9fc85a5a5bb84945ebd2216483eee96f8e6856095835fae03693 | 500 | 585 |
| `pac/cg.ypf` | 1093995831 | dba5306168d3ad86bcbc6854f1374405a387fb90d8f97b3b656b8bd16e09ec74 | 500 | 2924 |
| `pac/cgsys.ypf` | 6798849 | f5d670d9ea56e1723d4ecd9190fca50cb4f25637180733f4e7339cbcda63bbac | 500 | 1050 |
| `pac/se.ypf` | 6671934 | f3ee43e57b393d344e88ce0276e2b3ed7a996ca6712e17fb41604016e0133afd | 500 | 191 |
| `pac/sn.ypf` | 44368325 | 08be74fe97aa33f9991e21546c8c16306f28396432182b312a3ceb20d6f0c059 | 500 | 21 |
| `pac/st.ypf` | 259653895 | 60678ad19e505333acdceba9844913999b2356a9cb7c30d9ee8ec2af97ef861f | 500 | 1399 |
| `pac/vo.ypf` | 705511336 | 17a552a498c432d6867c985cc5a696308a617e1ff6c56b7891a68bc996a8a814 | 500 | 9439 |

### Other files with a .ypf extension

| File | Bytes | SHA-256 | Type |
| --- | ---: | --- | --- |
| `pac/fake.ypf` | 18964484 | 58252d191d57a09d8ba4dd94e588b49b9edcb3632c66016cf41062e4eb957d25 | MPEG program stream |
| `pac/normal_bad.ypf` | 72462340 | 707e8fb9c36a7945a86f5db17a6a21b3acd152ac8590f0596762b833aa11a812 | MPEG program stream |
| `pac/normal_good.ypf` | 77156356 | 53b3b82e21fd979213747e63f61eabd849c1f144d7b2faee19abd0a8c011692c | MPEG program stream |
| `pac/op.ypf` | 138881028 | 4623b7375f734e8905970c6d9522358458602354f28351da462b09e3d3a54245 | MPEG program stream |
| `pac/special_bad.ypf` | 70860804 | 66d40bb76ce2760efa253ae3030289da9044ee36860deb83110d3d1134298590 | MPEG program stream |
| `pac/true_end.ypf` | 90521604 | 43429aba102081e80c8ca6738517278ccacf8dd1a3f2f47d12708b0386a2cbc3 | MPEG program stream |

## YBN scripts

`pac/bn.ypf` contains 578 YSTB version 500 files and seven companion tables. The parser and the CLI both find 166,333 instructions.
Of 37,761 WORD records, 37,545 match MeguLit `words` byte for byte.

The other 216 are the ASCII WORD arguments in `yst00111.ybn`, which `words` omits. MeguLit's `ystb` instruction API returns the same 216 byte slices as our parser.

The files below have an empty argument section. MeguLit finds no instructions in them, while their headers and the CLI agree on these counts.

| Script | Instructions |
| --- | ---: |
| `yst00063.ybn` | 1 |
| `yst00070.ybn` | 1 |
| `yst00073.ybn` | 1 |
