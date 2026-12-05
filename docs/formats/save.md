# Ordinary save records

The optional `Host::save_storage` interface keeps writable saves separate from
read-only game assets. The CLI enables it only when `YURIS_SAVE_DIR` is set to an
explicit directory. Reading a missing save does not create that directory. The
default host still reports save commands as stubs. This is not full game saving.

`SAVE DNO SET` encodes a snapshot immediately. Changing the source variable later
does not change that record. `SAVE FILE` merges the staged records into a file.
`SAVEEND` discards the staging window. A successful file write consumes it; a
failed read, encoding, write or replacement leaves it available. The host writes
a temporary file, flushes it and replaces the destination after completion.

Memory saves, grouped variables, image records, menu state and engine settings
remain unsupported. With a writable store enabled, those operands return an
error. Without a store, the existing host fallback is used.

## Observed layouts

All integers below are little-endian. These layouts were read in the native
handlers of Four-leaf (247), Eroge (290), euphoria (500), Erewhon (481) and
Drapri (555). Corresponding value routes were also checked in the second 500
build, Maggot baits, Fraternite HD, both Neko builds and Sacrifice Villains.

| YSTB | Container version | Value compression | Record layout |
|---|---|---|---|
| 247 | `0xf7` | None | Sequential |
| 290, 500 | `0xc0` | Zlib | Indexed |
| 481 | `0x1e1` | Raw Snappy | Indexed |
| 555 | `0x1e0` | Raw Snappy | Indexed |

Observed: the 16-byte file header is `YSSD`, container version, record count and
a fourth word. For indexed files the fourth word is 1024, followed by 1024
absolute offsets. DNO 1's offset is at byte 16. Record data begins at `0x1010`.
An indexed record contains:

```text
u32 DNO
u8  kind
u8  auxiliary
u16 variable
u32 packed_length
u32 raw_length
u8  payload[packed_length]
```

Observed: ordinary values use kind 0 and auxiliary byte 1. The 481/555 writers
store the source variable number; the older indexed writers store zero there.
Ordinary loading does not use those two fields to choose a destination. A 247
record instead starts with `u32 DNO, u32 kind`, followed by its uncompressed
body. DNO ranges are 0–8191 for 247 and 1–1024 for the indexed files. FILE LOAD
DNO 1024 has a separate memory-bundle route in 481/555, which is not implemented.

Observed: an ordinary value body is:

```text
u32 type                 // 1 = signed integer, 2 = float, 3 = string
u32 rank
u32 dimensions[rank]
u32 data_length
u8  data[data_length]
```

Observed: a scalar or selected cell has rank zero. A whole array carries its
dimensions in row-major order. Integer and float cells occupy eight bytes;
float bits are stored without arithmetic. Each string cell is a `u32` length
followed by that many bytes, without a terminator. Native string operations stop
at an embedded zero byte. Native string loading writes from flat cell zero,
even when LET selects another cell. Numeric cell loading uses the selected cell.

## Preservation and limits

Observed: indexed rewrites keep physical record order, replace matching DNOs in
place and append remaining staged DNOs in increasing order. The implementation
keeps unknown indexed records byte for byte, including uninterpreted fields.
Known 247 image records can be located and preserved; an unknown 247 kind has no
proven boundary and prevents rewriting. A damaged or unsupported container is
left unchanged. Selected indexed reads check the selected record; rewriting
requires the entire record list and index to agree.

Implementation limits: files and staging are bounded at 64 MiB. Ordinary decoded
data is bounded at 40,000,000 bytes and rank at eight. Loading requires exact
numeric cell counts, types and array dimensions. Native code has unchecked
copies for malformed lengths; those inputs are rejected here. Filenames are
flat CP932 names of at most 32 bytes before a missing `.sd` is appended.

Observed: 481/555 readers reject strings longer than 4096 bytes. Their writers
do not apply the same guard. This implementation refuses such writes before
changing the file, rather than publishing a record the native reader rejects.
Other versions retain the VM's existing string byte limit.

The writer emits Snappy literals and zlib stored blocks. The streams represent
the same value bytes; compressed bytes need not match the native compressor.
It rebuilds offsets including every DNO word. A native indexed append path can
omit that word from later offsets; reproducing that malformed output would
conflict with preserving a readable destination.

Synthetic tests cover the five layouts, typed arrays, selected cells, float bits,
staging lifetime, unknown-record preservation and failed replacement. Native
function-level interoperability and full save/load/continue comparisons are
separate evidence. Full gameplay saving remains incomplete.
