# YPF archives

## Standalone version 481 (0x1E1)

**Observed (481).** The 32 archives listed in the [Erewhon sample record](../games/erewhon.md)
all use this header. Integers are little-endian. Offsets are absolute from
the start of the archive.

| Offset | Size | Field | Evidence in version 481 |
| ---: | ---: | --- | --- |
| `0x00` | 4 | Signature | Observed. `59 50 46 00` (`YPF\0`). |
| `0x04` | 4 | Version | Observed. All samples report `481`. |
| `0x08` | 4 | Entry count | Derived. It agrees with the number of complete records and the reference list. |
| `0x0C` | 4 | Index end | Derived. This is the absolute byte offset after the last record and the lowest payload offset in every sample. |
| `0x10` | 16 | Unidentified | Observed. The index records start at `0x20`. |

**Derived (481).** Exactly the declared number of variable-length records
fills the range from `0x20` up to the index end in every sample. A record
has the following fields in order.

| Size | Field | Evidence in version 481 |
| ---: | --- | --- |
| 4 | Name checksum | Observed word. Interpretation derived from the cross-build comparison below. |
| 1 | Encoded name length | Derived. Complement the byte, then apply the swaps below. |
| length | Encoded name | Derived. XOR every byte with the archive's name mask, `0xFF` in every 481 sample, to obtain the raw name. The mask is the one that makes every name checksum match. |
| 1 | File type | Observed values `0`, `2` and `6`. The reader exposes the value without interpreting it. |
| 1 | Compression flag | Derived. `0` gives stored bytes of equal packed and unpacked sizes. `1` gives a zlib stream. |
| 4 | Unpacked size | Derived from the output byte counts. |
| 4 | Packed size | Derived from the payload ranges and zlib stream lengths. |
| 8 | Payload offset | Observed low 32-bit offset followed by four zero bytes in all samples. An unsigned 64-bit offset is inferred. |
| 4 | Entry checksum | Observed word. Interpretation derived from the cross-build comparison below. |

**Derived (481).** The paired byte values below are swapped in either
direction after the bitwise complement. Values outside the pairs are kept.
The ten confirmed pairs collectively appear across the 48,554 checked records.

| Evidence | Pairs (decimal) |
| --- | --- |
| Derived from version 481 index boundaries and decoded names | 6 ↔ 53, 12 ↔ 16, 13 ↔ 19, 17 ↔ 25, 21 ↔ 27, 28 ↔ 30, 32 ↔ 35, 38 ↔ 41, 44 ↔ 47, 46 ↔ 50 |
| Inferred for version 481 from GARbro's fallback table | 3 ↔ 72, 9 ↔ 11 |

**Derived (481).** The masked names become Shift-JIS byte strings. Their
displayed spellings agree with the black-box list, including 1,554 records
containing non-ASCII bytes. The core keeps byte identity. The CLI converts
names to Unicode for listing and filesystem paths. `--name` encodes the
argument as Shift-JIS and compares the resulting bytes exactly.

**Observed (481).** The v1.00 and v1.01 `bn.ypf` indexes share 425 raw names.
All 425 prefix words are identical. The 252 entries with identical unpacked
SHA-256 values also have identical suffix words. The suffix words differ
for all 173 entries whose data changed. CRC-32 and Adler-32 of the decoded
name and packed or unpacked data did not identify the two YPF algorithms.

**Derived (481).** These correlations support interpreting the prefix as a name
checksum and the suffix as an entry checksum. The cross-build checks below
establish the name-checksum algorithm. The entry-checksum algorithm remains
unresolved, and the reader exposes its stored value. It also verifies the
separate Adler-32 trailer from the zlib specification and the decoded byte
count.
[RFC 1950](https://www.rfc-editor.org/rfc/rfc1950),
[RFC 1951](https://www.rfc-editor.org/rfc/rfc1951).

**Host test (481).** A synthetic index record exercises nonzero high offset
bits with a declared source extent above 4 GiB. **Open.** Real archives above
that boundary are still unverified.

**Observed (481).** Entries can share a complete packed byte range. Of
the 48,554 records across 32 archives, 690 reuse a range already claimed
by another record in the same archive. They appear in the two copies each
of `cg.ypf`, `cgsys.ypf`, `se.ypf` and `vo.ypf`. The distinct ranges in
the sample have zero partial overlaps. The reader permits shared ranges.

## Additional supported layouts

**Observed and derived.** The same signature, count, file type, compression,
size and checksum fields occur in the other sampled versions. The table
below lists the interpretation of the word at byte 12, the offset width
and the filename checksum algorithm validated against each index.

| Version | Byte 12 | Offset | Name checksum | Length swaps | Observed mask |
| ---: | --- | ---: | --- | --- | --- |
| 247 | Index length after byte 32 | 4 bytes | Adler-32 | Common table without 3 ↔ 72 and 6 ↔ 53 | `0xFF` |
| 290 | Index length after byte 32 | 4 bytes | CRC-32 | Common table | `0xBF` |
| 481 | Absolute index end | 8 bytes | MurmurHash2, seed zero | Common table | `0xFF` |
| 490 | Absolute index end | 8 bytes | MurmurHash2, seed zero | Common table | `0xFF` |
| 500 | Absolute index end | 4 bytes | CRC-32 | Common table | `0xFF` |
| 500 | Absolute index end | 8 bytes | MurmurHash2, seed zero | Modified common table | `0xC9` |

**Derived (500 wide layout).** The modified table uses 3 ↔ 10, 17 ↔ 24
and 20 ↔ 46 in place of 3 ↔ 72, 17 ↔ 25 and 46 ↔ 50.
The other pairs stay the same. Index boundaries, checksums and read-back
payloads distinguish the wide layout from the narrow variant in euphoria.
**Inferred (247, 290, 481, 490, 500 narrow).** Common-table pairs outside
the lengths exercised locally come from the published GARbro fallback
tables.

**Derived.** The reader tests the byte XOR masks against the complete
set of name checksums. This recovers the observed masks from the index,
including both profiles sharing version 500. An index whose checksums
match no mask, or more than one, is rejected in every version.
The trailing index word remains available as stored. Its algorithm is
still unresolved.

## Update archives

**Observed (481).** At startup the engine builds one table of every member of
every archive in `pac` (`0x460150`). `update1.ypf` to `update9.ypf` are set
aside while the folder is listed (`0x460af0`) and added last, in ascending
order. When an update archive repeats a name,
the earlier entry is dropped. A name repeated by any other archive stops the
game with a diagnostic. The single lookup over that table (`0x40d7c0`) serves
images, sounds, YMV and data files alike. MOVIE opens its file directly.

In Erewhon, 28 images of `update1.ypf` replace members of `cg.ypf` and 11 of
`update2.ypf` replace members of `cgsys.ypf`. Every pair differs in content.
No other sample has a member that an update archive replaces.

[Sound lookup](sound.md) records the same rule for 290, 500 and 555, and that
247 rejects duplicate names even from an update archive.

## Other reported versions

**Inferred for this project.** GARbro documents or handles archive
versions 222 (`0xDE`), 300 (`0x12C`) and 406 (`0x196`), for which this
project has no sample coverage. Its fallback rules give version 222
eight additional record bytes. Only the standalone layouts in the
tables above are supported.
[GARbro YPF format code](https://github.com/morkt/GARbro/blob/master/ArcFormats/YuRis/ArcYPF.cs),
[MIT license](https://github.com/morkt/GARbro/blob/master/LICENSE).

## Verification

The Erewhon archive indexes and entries were compared with the black-box
MeguLit YPF reader. See the [sample record](../games/erewhon.md) for counts,
file hashes and the oracle revision. GARbro's format details were consulted
for the swap-table entries outside the sample coverage, the older offset
layout and the checksum conventions used by its writer.
