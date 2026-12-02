# Erewhon

## Tested builds

- Japanese installation and bundled patch copies, including the v1.02
  download and package updates. 17 YPF archives and 24,297 records.
- Chinese-localized installation and bundled patches. Its installed
  `bn.ypf` matches the v1.02 package update. 10 YPF archives and 22,876 records.
- v1.00 and v1.01 script sets and the v1.01 update. 5 YPF archives and
  1,381 records.

Build names come from the installation and patch folders. The version column
shows the value in the archive header. Byte-identical copies share a row.

## YPF archives

We listed and extracted each of the 32 copies with the CLI. The names, sizes,
compression flags, offsets and unpacked SHA-256 hashes of all 48,554 records
match MeguLit's `ypfList` and `ypfRead`: 3,392 zlib entries and 45,162 stored
ones. A separate run with `--name` extracted a single entry with a Shift-JIS name,
and its SHA-256 matches too.

The MeguLit reader used for comparison is `services/original-engines/yuris.cjs` at
revision `700cc014`, SHA-256
`73a0de6166dbf809ae38c4e80abf8552a07eb8fa3a48866a794d22b1558527d1`.

| Archive | Bytes | SHA-256 | YPF version | Entries | Copies |
| --- | ---: | --- | ---: | ---: | ---: |
| `pac/bn.ypf` (v1.00 script set) | 3907926 | 290cde9eea44900a23580f7aae5e7762dab81e786be2499eacd0b4636fa62a75 | 481 | 425 | 1 |
| `pac/bn.ypf` (Japanese installation and bundled patch copy) | 3936016 | 7ab04a144708ac1e952925c9da0e85d1e93b52e40b4bdfc681b977ffd9940546 | 481 | 425 | 2 |
| `pac/bn.ypf` (v1.01 script set and update) | 3937559 | 1c85c3c1319c9a300d9a3fd3a6d090f6404ecf96fc4fb4c2162e363c8f4d422d | 481 | 425 | 2 |
| `pac/bn.ypf` (v1.02 download update) | 3937665 | c7fbfb01ef427178e51a2a5f607a0ab39c2138d046dc4ccf86848a32fd24ad6d | 481 | 425 | 1 |
| `pac/bn.ypf` (v1.02 package update and Chinese installation) | 3939278 | b9cfefe07f7775417230175b21248e82311c012eba8fca1927976831399da1ac | 481 | 425 | 2 |
| `pac/cg.ypf` | 1677711654 | b95b48efafa46da3d5d4cc38ac292ead213aa1d85ff2dfac7dee1b528e6ec1ac | 481 | 1837 | 2 |
| `pac/cgsys.ypf` | 34926370 | f35e5e0eede1d1422eb0fadbc62d0ed21545285b9b3339966898ee82d053edc6 | 481 | 1758 | 2 |
| `pac/se.ypf` | 12152443 | 02df2f9b31829073dd9ac9ca52c73bc28331c24ae1317418172633f759019e60 | 481 | 145 | 2 |
| `pac/sn.ypf` | 90397304 | 27bffcbe061050c2b91a06fd44e1faa4c89951dd6df7917f3e5c2b2035909a3c | 481 | 47 | 2 |
| `pac/stand.ypf` | 268835131 | 3f9b52febbc197fdf3f66acd0b63f4d4e14ec20f970d8cc3cf12f78864679433 | 481 | 697 | 2 |
| `pac/update1.ypf` | 43021558 | a6acb13f8a50981e9acaf4145aa14eefc3f194f57487c3e08fb64c52f6e6d932 | 481 | 53 | 6 |
| `pac/update2.ypf` | 330705 | 1324b6c7a6db6d12cde0f3a7d24160ce702d138c19f2885b008a9a70bd310c4f | 481 | 20 | 4 |
| `pac/vo.ypf` | 972061090 | d3ce042d8cd417071ae220b61e9378d09ea759eec849b64058967a9dccb29265 | 481 | 9364 | 2 |
| `pac/vof.ypf` | 538261924 | f5edb953e462fe5cfefcbf08a0c8be2156b8e2dae1962f1b4c5386e3c880867f | 481 | 8530 | 2 |

## MPEG files with a .ypf extension

Both the CLI and MeguLit reject all 26 copies, as the files begin with an MPEG
program stream pack start code (`00 00 01 BA`).

| File | Bytes | SHA-256 | Copies |
| --- | ---: | --- | ---: |
| `pac/ed1.ypf` | 63127556 | f91119aabdd9f4d84abe32d0b70f009c447b2dbbf075345ab36e5354a16fe8ad | 2 |
| `pac/ed2.ypf` | 63127556 | c49ab88421f22da25b3e5fa42d2c77fdd05bf5b7cd4990584bcb6328ad60dead | 2 |
| `pac/ed3.ypf` | 73578500 | 720843fd41338621c2be200f0a935693736691d28bf48731f8d27a7b833f5b48 | 2 |
| `pac/ed4.ypf` | 52744196 | 8e4b8bbf4f06a92898cdd51afb860d61fe46bb689b339bbf017f6df62d9c1a4b | 2 |
| `pac/ed5.ypf` | 63127556 | 97168097cfe736ea64d17d3a39f32f0140de6a4e55a242c9e5c40cf2fe4372d3 | 2 |
| `pac/ed6.ypf` | 75532292 | 902c7a9ca79e246dc5e1b5419752e816dc99ddd72e4d1a55b258f96fd176a072 | 2 |
| `pac/ed7.ypf` | 69023748 | 67c9fb43704df5cdced31f72a94be52624523a67f00d4a18a7692f4536ff28ae | 2 |
| `op_chs.ypf` | 98019328 | 31f52072e5dc34173309fb396c4d3c701c97dad7ad8e3018a33c5a25a60ea26e | 4 |
| `pac/op.ypf` | 103520260 | 1427bb5b17a50292eb2b6aa6a5ae2f520b7f8fd581b256676572849f861ff6c9 | 2 |
| `trailer_chs.ypf` | 48617472 | c8b4efa603c2827fdcd47a59235e1cdabab7a580d42b2d9f749a90a52f47d51e | 4 |
| `pac/trailer.ypf` | 53587972 | c364df74372d4c617b18c7352db9f864a2994283719f8b9a326d4ad1a403a3e8 | 2 |

## YBN scripts

Eight copies of `bn.ypf` hold the scripts. Each contains 418 YSTB files and seven
companion tables, all version 481.

| Build or archive variant | `bn.ypf` SHA-256 prefix | Copies | YSTB version | Scripts per copy | Instructions per copy | WORD records per copy |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| v1.00 script set | `290cde9eea44` | 1 | 481 | 418 | 182452 | 39629 |
| v1.01 script set and update | `1c85c3c1319c` | 2 | 481 | 418 | 183590 | 39626 |
| Japanese installation and bundled patch copy | `7ab04a144708` | 2 | 481 | 418 | 183590 | 39626 |
| v1.02 download update | `c7fbfb01ef42` | 1 | 481 | 418 | 183656 | 39625 |
| v1.02 package update and Chinese installation | `b9cfefe07f77` | 2 | 481 | 418 | 183656 | 39625 |

For all 3,344 script files, the parser and the CLI agree with the headers. All
317,008 WORD records (14,781,631 bytes) match the raw bytes returned by MeguLit
`words`, in the same order. Instruction counts match `ystb` for 3,320 files. The
rest are three scripts without arguments, the same ones in each of the eight
archive copies, for which MeguLit returns an empty list.

| Script | Instructions in archive and CLI | MeguLit `ystb` | Copies |
| --- | ---: | ---: | ---: |
| `yst00116.ybn` | 1 | 0 | 8 |
| `yst00138.ybn` | 2 | 0 | 8 |
| `yst00167.ybn` | 2 | 0 | 8 |

| Pair | Files with changed extracted YSTB bytes | Files with changed disassembly |
| --- | ---: | ---: |
| v1.00 to v1.01 | 169 | 169 |
| v1.01 to v1.02 package update | 9 | 9 |
| v1.02 download to v1.02 package update | 418 | 0 |

Across all ten pairs of distinct bundles, scripts whose extracted files are
byte-identical also disassemble identically. The two v1.02 bundles use different
XOR masks but produce the same disassembly.
