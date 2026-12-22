# Save records

The optional `Host::save_storage` interface keeps writable saves separate from
read-only game assets. Desktop play enables it for 247, 290, 500 and 481/555 mode 0,
using the selected game directory's `save` subdirectory. Windows play also resolves modern
modes 1..3 with an explicitly selected, recognized engine image. `YURIS_SAVE_DIR` overrides the
physical store. Text, render and oracle modes require that explicit override.
Reading a missing save does not create a directory. Hosts without a store keep
the existing fallback. This is not full game saving.

`SAVE DNO SET` encodes a snapshot immediately. Changing the source variable later
does not change that record. `SAVE FILE` merges the staged records into a file.
`SAVEEND` discards the staging window. A successful file write consumes it; a
failed read, encoding, write or replacement leaves it available. The host writes
a temporary file, flushes it and replaces the destination after completion.

**Observed (247, 290, 481, 500, 555).** LOAD without FILE and without a memory
slot measures the absent FILE string through a null pointer, which crashes the
engine (Four-leaf `0x4238ec`, Eroge `0x42f748`, euphoria 1.02 `0x438434`,
Erewhon `0x4470b0`, Drapri `0x444654`). The VM skips the command. A FILE that
does not exist gets diagnostic 102100, and the VM reports an error. In 481 and
555, SAVE with MEM -1 and no FILE opens the static name left by the last SAVE
FILE and merges into that file. With no earlier name both opens fail and the
engine reports diagnostic 102140. The VM reports an error in both cases.

The same store enables memory banks and typed variable groups for
481/555. A graphical host also supports CPU bitmap records in all five
versions. Menu state and engine settings remain unsupported.
With a writable store enabled, those operands return an error. Without a
store, the existing host fallback is used.

## Startup paths

For 481/555, `Host::system_paths` can supply one startup snapshot before variable
initialization. Scalar `$105`, `$106`, `$107` and `@112` then read its save path,
AppData path, Documents path and save mode. Raw string bytes are retained. An
unknown field returns Unsupported; a known empty string stays empty. A host
without a snapshot keeps ordinary variable reads.

Version 290 reads the snapshot's save path through scalar `$52`. The modern
path and mode slots do not apply to that version. Its selected original getter
at `0x41195c` dispatches slot 52 to `0x411a28` and copies the fixed `save\`
string. Version 500 does the same through scalar `$57` (euphoria 1.02 `0x41acb9`,
disc build `0x41abbd`). Version 247 has no such getter, and its scripts write
`save/` themselves.

**Observed (247, 290, 500).** SAVE and LOAD put the FILE name below a fixed
relative folder. Four-leaf formats `.\save\%s` (LOAD `0x423b14`, SAVE `0x426500`).
The other two format `.\%s%s` with the literal `save\`: eroge LOAD `0x42fab4` and
SAVE `0x433c7c`, euphoria 1.02 LOAD `0x4386af` and SAVE `0x43c43f`, disc build LOAD
`0x4385b3` and SAVE `0x43c343`. SAVE creates a missing folder first (Four-leaf
`0x427298`, eroge `0x433ddf`, euphoria 1.02 `0x43c5a1`, disc build `0x43c4a5`).
These engines have no save mode and do not read `yssfs.dat`. The CLI uses `save\`
in the selected game directory for their desktop store, and for the script's
paths when an explicit override moves the physical store.

The CLI's mode 0 string is exactly `save\`. Its physical root is resolved from
the selected canonical game directory, independently of the process's current
directory. This is a host input contract. It does not claim that a particular
PE was selected from that directory. The original normal startup sets its CWD
from the module directory; that setter has only been inspected statically.

For 481/555, the startup mode comes from word 21 of `yssfs.dat`. The reader consumes at most
128 bytes into a zeroed buffer. A partial DWORD retains its bytes. Values 0..3
are accepted; an invalid value or a failed open keeps the fresh startup default,
0. An opened empty file selects 0. This snapshot does not implement runtime
settings changes.

Modes 1..3 need the selected engine's vendor/product identity. Windows `play` and `oracle` accept
`--save-engine original-engine.exe`, resolved within the selected game directory.
For `oracle`, `YURIS_SAVE_DIR` must supply the physical replay store.
The selected image resolves the logical identity while that override keeps the writes in the test directory.
The PE is read as data and is never executed. A bounded PE32 reader recognizes the
481/555 path-producer family and its formatter wrapper. Address operands are
normalized for complete instruction fingerprints, then checked for consistent
roles, permissions, mapped ranges and bounded literal references. Duplicate
producers and unsupported images remain unknown. Identity comes from the referenced
vendor/product literals, independently of the executable name, caption and version
resources. The same result constructs `$105` and the physical store:

| Mode | Base directory | Tail |
| --- | --- | --- |
| 1 | AppData | `\vendor_SaveData\product\save\` |
| 2 | Documents | Same tail |
| 3 | Documents | `\My Games` followed by that tail |

Components must be valid CP932 Windows filenames. Raw ANSI folder bytes remain
available to scripts; a separate Unicode folder query supplies the physical
filesystem location. Both folder queries use `fCreate=0`. Reading missing saves
does not create directories. Without the selected identity or a required folder,
the path stays unknown and natural file I/O returns Unsupported. An explicit store
remains usable without an identity; it does not make `$105` known. When an identity
is supplied, an explicit store still overrides only the physical location.

On Windows, AppData and Documents use `SHGetSpecialFolderPathA` with `fCreate=0`.
No separator or encoding conversion is added. The host reports failed calls as
unknown. The original ignores the BOOL; its real failure-buffer contents and
long-path behavior have not been paired.

`FILEINFO` maps the complete supplied save-directory prefix to the same physical
store as SAVE/LOAD. Mode 0 retains the `save` component. Modern modes 1..3 use their
resolved absolute prefix. It does not redirect bare `config.sd` or `save2`. A CP932
character's trailing `0x5c` remains part of the filename. Names within the store
are still flat filenames; nested names and metadata larger than a DWORD remain
unsupported. An explicit oracle config overlay retains its existing priority.
The override/oracle combination has not received a complete flow comparison.
FILEACT uses the same mapping; see [file actions](vm.md#file-actions). A FILE
query for the folder with a trailing separator finds nothing in 247 (helper
`0x421a55`, FindFirstFileA) and 500 (helper `0x434e19`), by static reading.

For 481/555 and a root named `save`, the bounded filesystem results are `EXIST / SIZE`:

| Input | Missing | Directory | 17-byte file |
|---|---|---|---|
| FILE `save` | 0 / 0 | 0 / 0 | 1 / 17 |
| FILE `save\` | 0 / 0 | 0 / 0 | 555: 1 / 0; 481: 0 / 0 |
| FOLDER `save` | 0 / 0 | 1 / 0 | 0 / 0 |
| FOLDER `save\` | 0 / 0 | 0 / 0 | 0 / 0 |

The final row preserves FindFirstFileA's trailing-separator failure. In 555 the
FILE EXIST resolver removes that separator, while FILE SIZE does not reuse its
normalized name. These selected original handlers were compared with an empty
cache/compiler/archive view and resolved parser inputs. Hits in nonempty native
resource catalogs are outside this filesystem comparison.

Separate original controls cover the initializer, `yssfs.dat` reader and raw
getters. Synthetic archives also exercise the actual CLI desktop host with no
override: SAVE, FILEINFO, LOAD and continued execution use the selected root.
Captured folder bytes match the fixed original getters. These controls do not
prove a natural original startup or complete game save/load/continue flow.

## Image records

`SAVE DNO ID` captures the selected bitmap immediately. FILE and MEM use the
same staged record. ID takes precedence over a valid SET operand. An IDNO is
appended even when it is zero; IDNO alone does not select an image. A SAVE
without DNO can flush earlier records without capturing another image.

`LOAD FILE/MEM DNO ID` requires an existing bitmap. It recreates that node with
the saved dimensions and pixels. Its Z becomes 1, X/Y become 0, E becomes 1,
and A becomes 256. The new node follows existing equal-Z siblings. Other
aliases of the old backing keep their image. The saved source properties and
process pointers are not restored. Operand expressions are evaluated before
the target lookup. A missing ID target is reported before the handler reads
the selected save. Image LOAD continues the current command
chain; it does not use group LOAD's pass yield.

Versions 247 and 290 name the number `NO`. There NO alone also selects an
image, whose name is then only the number suffix. Version 500 has no number
operand. MEM exists only in 481/555.

Observed in the seven fixed modern builds: kind 1, auxiliary 1, variable 0.
The default image codec is zlib, independently of ordinary value compression.
Its decoded body is:

```text
u32 header_length
u32 pixel_length
u8  opaque_header[header_length]
u8  BGRA_pixels[pixel_length]
```

| YSTB | Header length | Width / height in header |
|---|---:|---|
| 290 | `0x298` | `0x258` / `0x25c` |
| 481 | `0x640` | `0x78` / `0x7c` |
| 500 | `0x7e0` | `0x258` / `0x25c` |
| 555 | `0x690` | `0x88` / `0x8c` |

The reader uses only the two dimensions from the opaque header. The writer
zeros its other bytes. Pixel rows remain in order. Stored alpha bytes survive,
but the recreated bitmap's alpha flag is false. The original handlers in
Erewhon and Drapri accepted an independent writer with this zeroed header.
Their controlled image operations also restored the values above. The other
five builds have separate static readings of these fields.

Function-level tests in Erewhon and Drapri read native FILE and MEM images
through the Rust renderer. Both native readers then accepted the renderer's
new images and its re-encoded native images. The checks compared all BGRA
cells and the recreated node's dimensions and defaults. Native argument
parsing, window dimensions and initial CPU cells used explicit fixtures.

Implementation limits: positive dimensions, width at most 8192, and at most
40,000,000 pixel bytes. Header size, decoded size and the exact four-byte cell
count are checked before restoring a target. The original unchecked copies
for malformed sizes are not reproduced. Replacement also checks the renderer's
768 MiB scene budget. Shared old backing still counts; a rejected replacement
keeps the old node and its properties. GPU, texture, YMV and group targets
and nondefault compression modes remain unsupported.
The terminal host has no image renderer. ID combined with group staging is
rejected; the native size helper can receive a null source in that combination.

### Older image records

**Observed (247, 290, 500), by static reading.** The size helper, the encoder and
LOAD's image branch are at:

| Build | Size | Encoder | LOAD |
|---|---|---|---|
| Four-leaf (247) | `0x426c24` | `0x426d38` | `0x4238ec` |
| eroge (290) | `0x4345fc` | `0x43475c` | `0x42f748` |
| euphoria 1.02 (500) | `0x43cde8` | `0x43cf48` | `0x438434` |
| euphoria disc (500) | `0x43ccec` | `0x43ce4c` | `0x438338` |

Versions 290 and 500 use the container fields and the zlib body above. The rows
of 290 run from the bottom of the picture upward, those of 500 from the top.

A 247 record has no packed length and no compression. After `u32 DNO, u32 kind = 1`
come the same two lengths, a header of `0xb0` bytes and the rows. Width and height
are at `0x48` and `0x4c`; the byte at `0x74` is the depth, always 24. Rows hold BGR
cells, are padded to four bytes and run from the bottom upward. The bitmap's alpha
plane is a separate buffer that SAVE leaves out, so a loaded image is opaque.

LOAD reports 108110 when the header length differs from the build's own (247
`0x4240ed`, euphoria 1.02 `0x438906`, disc build `0x43880a`). The 247 and 290
handlers also refuse a pixel length that three does not divide (247 `0x424127`),
although 290 stores four bytes per pixel. SAVE has no such check. A
290 image therefore loads only when width times height is a multiple of three. The
VM keeps both sides of this rule. Afterwards all three recreate the node with the
defaults above (247 `0x432468`, 290 `0x44956c`, 500 `0x4531ec`).

A second SAVE to a staged DNO replaces the record in 247. The later handlers report
102170, and the VM reports an error.

No image record written by an original 247, 290 or 500 engine has been read here.

These are bitmap operations. Full game recovery and original frame timing
remain open. The original helper also refreshes an internal timeGetTime sample;
its effect on complete save/load/continue timing has not been paired.

## Variable groups

Observed: a present `G_INT`, `G_FLT` or `G_STR` selects class 1 of that type.
The suffixes `2`, `3` and `4` select the corresponding class. Zero-valued
operands still count as present. Multiple flags independently select the
highest class and highest type, with INT before FLT before STR. For example,
`G_INT4 G_FLT` selects only FLT class 4. A group flag takes precedence over SET.
These selectors apply to SAVE. LOAD's group arguments are described below.

Observed: the group scans current ordinary descriptors by increasing slot
number. It uses their current type and retained YSVR class, including slots
activated by other scripts. It saves each complete scalar or array. YSVR
visibility is independent of class; class 0 is never selected by these flags.

Observed: the outer record has kind 2, auxiliary 1 and variable 0. Its payload
is a sequence of inner records, without another compression layer:

```text
u8  kind = 0
u8  auxiliary = 1
i16 destination_slot
u32 packed_length
u32 raw_length
u8  compressed_value[packed_length]
```

Each inner body uses the ordinary value format and versioned codec below.
The outer packed length includes each inner header and compressed body; its
raw length includes each inner header and decoded body. An empty group has
both lengths zero. LOAD reads destinations from the inner headers and needs
no LET. Matching current types and dimensions are required.

Observed: a successful group LOAD ends the current task's command chain in
that scheduler pass, including for an empty group. Its next instruction is
already selected. Other tasks can run, and a pending TASK RESTART can start
another pass within the same live frame. It does not create a FRAME or TIME
wait. The terminal host resumes it at its next virtual frame.

Implementation limits: negative signed slots and duplicate inner destinations
are rejected. Decoding, target validation and allocation complete before any
cells change. Malformed records therefore cannot partially restore a group.
The aggregate decoded size, including inner headers, is bounded at 64 MiB;
the outer length hint is not used to allocate memory. These checks do not
reproduce unchecked native failure paths. Numeric groups copy backing cells
without calling system getters. Saving a selected system string slot below
1000 remains unsupported because its native refresh path is not yet closed.

### LOAD group flags

Observed: the fixed Erewhon system scripts pass `G_INT2`, `G_FLT2`, `G_STR2`
and their class-3 counterparts to the ordinary LOAD handler. These are script
helpers called through GOSUB. They are not separate native configuration
commands, and the handler does not special-case their filenames.

For a kind2 record, these flags do not filter the inner destinations by class
or type. They do not initialize slots omitted from that record. Native FILE
and MEM controls restored mixed types and classes through those compiled
helpers. A zero-valued G_INT2 and an omitted flag gave the same result.

The flags still undergo parameter parsing. In the fixed 481/555 parsers,
range code 3 compares only the low unsigned DWORD with 0 and 1. The high
DWORD does not participate. Floating inputs first truncate to signed i64;
an invalid conversion produces i64::MIN. Those conversion and high-word
boundaries have static evidence; this batch ran native controls for 0 and 1.

Implementation: 481/555 FILE or MEM kind2 loads accept the declared G flags.
On this route, expressions are checked in descriptor order before I/O.
Restoration and pass yielding use the same path as a group LOAD without G.
Unknown G names remain unsupported, including beside a known flag.

Other record kinds, missing records, FILE DNO1024 bundles, destination
operands ID/IDNO/LET, and combined FILE/MEM inputs with G remain unsupported.
These combinations have no paired original runs. The successful native
controls covered Erewhon with real resource readers, cache, GOSUB, parser
and LOAD. Startup callbacks, the script key, selected PCs and independent
kind2 input containers were explicit fixtures. They do not establish a
complete configuration flow or a full game save/load/continue comparison.

## Memory banks

Observed: 481/555 have 500 memory slots, numbered 0–499. The handlers use the
signed low 32 bits of MEM and DNO. `SAVE MEM=n` replaces that slot with a new YSSD
container. It takes staged DNOs 1–1022, then clears all staging, including DNOs
1023 and 1024. `SAVEEND` clears staging but leaves the slots alive. When both
MEM and FILE are present, the memory operation takes precedence. A MEM value
whose signed low 32 bits are -1 selects FILE instead; that route requires a
filename.

Observed: `SAVE MEM=99999` returns before ordinary DNO or group staging and
before file writing. It creates or replaces staged DNO 1024 without consuming
other staged records. Its kind/auxiliary/variable fields are 0/1/0. The payload
contains 500 consecutive slot entries:

```text
u32 slot_raw_length
u32 slot_packed_length
u8  zlib_bytes[slot_packed_length]  // present only for a nonempty slot
```

Observed: each nonempty entry encodes the slot's entire YSSD container. The
outer raw length is the sum of 4000 header bytes and the uncompressed slot
lengths. There is no compression around the complete bundle. Empty entries
contain no payload, even if their packed-length field holds a nonzero bound.
The observed default bundle codec is zlib. The native alternative codec mode
is not exposed by this host.

`LOAD FILE DNO=1024` restores the bank without requiring LET in 481/555. The
same DNO remains an ordinary value in older versions. A memory-source LOAD
has no bundle dispatch. Ordinary SET to reserved DNO 1024 is rejected in
481/555; the bundle command owns that record.

Observed: restoring an empty entry clears its used length but retains any
previous buffer. A later memory LOAD can still read that old container. Packing
the bank ignores that inactive buffer. The host preserves both states. Loading
an empty slot that has never held a buffer returns an error; the native helper
does not check its pointer or used length.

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
value or image body. DNO ranges are 0–8191 for 247 and 1–1024 for the indexed files. FILE LOAD
DNO 1024 has the separate memory-bundle route described above in 481/555.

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
requires the entire record list and its used index entries to agree. Version
290 can leave unrelated bytes in unused index entries. Rewriting ignores those
entries and clears them in the new index. Other indexed versions still require
unused entries to be zero.

Implementation limits: files, staging and memory-bank bytes are bounded at
64 MiB, including retained buffers and the bank's 4000 slot-header bytes. Bundle restoration checks
all lengths and decompresses before replacing the bank. A malformed bundle
therefore leaves the previous bank intact; native failure paths can modify
slots before reporting an error. Ordinary decoded
data is bounded at 40,000,000 bytes and rank at eight. Loading requires exact
numeric cell counts, types and array dimensions. Native code has unchecked
copies for malformed lengths; those inputs are rejected here. Filenames are
flat CP932 names of at most 32 bytes before a missing `.sd` is appended.

Observed: 481/555 readers reject strings longer than 4096 bytes. Their writers
do not apply the same guard. This implementation refuses such writes before
changing the file, rather than publishing a record the native reader rejects.
Other versions retain the VM's existing string byte limit.

The writer compresses Snappy and zlib streams with a greedy match search. Zlib
uses the fixed DEFLATE codes. Input that would grow is written as Snappy
literals or zlib stored blocks. The streams represent
the same value bytes; compressed bytes need not match the native compressor.
It rebuilds offsets including every DNO word. A native indexed append path can
omit that word from later offsets; reproducing that malformed output would
conflict with preserving a readable destination.

Synthetic tests cover the five value and image layouts, typed arrays, selected cells, float bits,
staging lifetime, unknown-record preservation, memory slots, bundles, typed
groups, group-load scheduling and failed replacement. Native
function-level interoperability and full save/load/continue comparisons are
separate evidence. Full gameplay saving remains incomplete.
