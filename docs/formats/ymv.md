# YMV animation

YMV stores individually obfuscated JPEG frames. Scripts select frames explicitly;
the FPS field is query metadata and does not advance an animation on its own.
This is separate from the MPEG/ASF [MOVIE family](movie.md). Native addresses
use the [build defaults](README.md#executables-behind-the-addresses): Erewhon
for 481, euphoria disc for 500 and Drapri for 555, unless another build is named.

**Observed (555 build comparison).** Drapri's YMV loader at `0x458660`
and Neko-nin disc/Steam at `0x4585e0/0x4585dc` share the registered-resource
distinction described in [the VM notes](vm.md#registered-resources-within-version-555).
Neko-nin can copy kind-4 bytes; Drapri's generic reader fails that case.
FILEACT registration remains a host stub. Other resource backends and the
complete paired YMV call chain remain open; the TEXT stand-in probe does
not validate YMV decoding or attachment lifetime.

## Native command behavior

**Observed.** The inspected 247 and 290 command tables have no YMV commands.
The other three builds have these independently inspected handlers:

| Version | YMV | YMVEND | YMVINFO | Source ownership |
| --- | --- | --- | --- | --- |
| 481 | `0x45a6d4` | `0x45b258` | `0x45b38c` | Attached to an existing CG image |
| 500 | `0x446f54` | `0x447a08` | `0x447a2c` | One global source |
| 555 | `0x4584a8` | `0x458eb0` | `0x458fe8` | Attached to an existing CG image |

| Command | 481 / 555 parameters, in table order | 500 parameters |
| --- | --- | --- |
| YMV | ID, IDNO, FILE, FRAME | ID, FILE, FRAME |
| YMVEND | ID, IDNO | None |
| YMVINFO | ID, IDNO, LET, NUM, SX, SY, FPS | LET, NUM, SX, SY, FPS |

ID and FILE are strings. IDNO is a signed 64-bit integer with a lower bound of
zero. FRAME has no numeric range guard. The four INFO selectors accept a low
unsigned DWORD of zero or one. All operands are evaluated and checked before
the target is resolved or any state changes. Floating inputs truncate toward
zero; invalid integer conversion produces the native indefinite `i64::MIN`.
Assignment tags do not change YMV operands.

YMV resolves an existing CG image, loads FILE if present, then draws FRAME if
present. Operand order in the script does not change that order. FILE alone
does not draw frame zero. FRAME uses the low signed DWORD and clamps to the
first or last frame. A frame request without a loaded source preserves pixels.
Drawing replaces the bitmap and its native alpha flag. Layer position, order,
opacity, clipping and other CG attributes remain in effect.

FRAME writes the CPU bitmap and marks it dirty. It does not upload or release
an existing texture, even when the CPU dimensions change. Texture drawing
retains its uploaded texels and tile dimensions. Position, scale, rotation and
pivot remain live. CPU pixel/hit queries read the new bitmap. An explicit
same-size TEXCOPY uploads the new CPU pixels to that texture.

| Version | FRAME dirty call | Explicit texture uploader | Draw uses saved tile dimensions |
| --- | --- | --- | --- |
| 481 | `0x45abda` | `0x40af04` | `0x41510d`, `0x4151e2` |
| 500 | `0x4473ae` | `0x40693c` | `0x4084d6`, `0x40858b` |
| 555 | `0x45883e` | `0x4079a0` | `0x40d1b5`, `0x40d28a` |

The desktop redraws after a successful FRAME bitmap write, including a cache
hit. FILE, INFO, END and a FRAME without a source do not dirty the window.
Dragging masks follow the new CPU pixels when the dirty frame is presented.
WINDOW REGIONID copies a snapshot; reissuing it reads the new bitmap. The
native region does not retain a bitmap reference or rebuild on FRAME alone.

The 500 loader releases its previous global source before looking up a new
file (`0x44718c`, release `0x4472d8`). A failed lookup leaves count zero and
retains width, height and FPS. The 481 and 555 loaders read the replacement
before releasing the old attachment (`0x45a962`, `0x458660`); a failed lookup
preserves the previous source. The host also preserves it when a replacement
fails safe format validation.

Missing files raise an unconditional native diagnostic and set the global
error latch. The loader returns -1, which the YMV handler ignores before its
same-command FRAME check. The scheduler then stops on the latch. The three
ERROR COM_YMV flags exist but do not gate this failure chain:

| Version | Loader / following FRAME check | Error latch setter / scheduler check |
| --- | --- | --- |
| 481 | `0x45a888` / `0x45a82b` | `0x467f8e` / `0x404159..0x40416d` |
| 500 | `0x44718c` / `0x4470d4` | `0x453358` / `0x403ea9..0x403ebd` |
| 555 | `0x458660` / `0x458604` | `0x46bde3` / `0x40425f..0x404273` |

The host returns an I/O error immediately, including when COM_YMV is zero.
It does not open the native diagnostic dialog or perform a same-command
FRAME after that error. This is an explicit host boundary: the last complete
bitmap survives instead of reproducing native partial writes.

SOUND and YMV share the host's native resource lookup. It applies the native
loose/pack priority, update archive and duplicate-member rules. The first pack
lookup builds a shared index and retains archive handles; subsequent reads may
move their file cursors. Lookup does not decode sound, change playback counters,
emit sound logs, or open an output device. YMV uses the configured pack priority
without entering the sound command or mixer paths.

YMVEND releases only encoded data and the cached frame. The layer's currently
displayed bitmap and all its attributes survive. In 500 only count is reset;
the other query metadata survives. Ending or recreating a CG image removes
its attachment. CG FILE preserves it. COPY and COPY2 preserve the destination's
attachment instead of copying the source's attachment. SWAP and SWAP2 move it
with the image (`481: 0x42eda5..0x42ef83`; `555: 0x42be9d..0x42c07b`).

YMVINFO uses selector presence, including a supplied zero. Its priority is
NUM, SX, SY, FPS. Results are the signed header DWORDs. A loaded source with
no selector leaves the destination unchanged. A valid 481/555 target without
an attachment writes numeric zero even with no selector. A 500 query always
reads global metadata; no selector leaves the destination unchanged.
LET uses the shared numeric result convention: metadata slot zero/flat zero
by default, integer or real output, and a type error for an in-bounds string
destination. Out-of-bounds flat cells discard the result before type checking.

An explicit missing CG target is an error. A trailing slash is removed before
the lookup, so `ID="a/"` selects the image `a` (481 `0x45a7a4`, `0x414779`);
a group is never a target. A bare YMV does nothing. In 500,
FILE without ID is valid and FRAME without ID does nothing.

In 481 and 555, YMV without ID reads FILE and then crashes attaching it to
the missing image (`0x45a888`, `0x458660`). FRAME crashes reading that
image (`0x45ab40`, `0x4587a4`). The host reads FILE and drops it unparsed,
so only a missing file is an error. FRAME does nothing, as in 500.

Missing ID in YMVEND is a no-op in 481 and 555. 555's release helper
accepts the missing image (`0x458fab`, `0x43b060`). 481 crashes when it
reads the missing image itself, at `[0+0x34]` (`0x45b34b`), before it
reaches the attachment. The host does nothing instead.

481 and 555 YMVINFO build the name without checking for ID (`0x45b38c`,
`0x458fe8`). IDNO alone looks up the image `.IDNO`. With neither, they
pass a null name to the parser and crash (481 `0x414424`). The VM then
queries no image, which writes zero like an image without an attachment.

Without drawing the host reads the size from the header of the color plane
and does not decode the frame. A frame with damaged pixel data only fails
when it is drawn.

## Numbered CG identity

**Observed.** Numbers form part of the native string name. Modern `ID="X",
IDNO=0` and literal `ID="X.0"` select the same image. Omitting IDNO selects X.
An additional IDNO=2 on X.0 selects X.0.2. Exact decimal suffixes matter:
X.01, X.+1 and X.-0 are distinct literal names. Signed 64-bit suffixes are
retained, including negative TIDNO values.

247/290 NO, NO2 and TNO use a lower bound of one. The 290 CGACT NO3 field has
no such guard and can append zero or a negative number. Modern IDNO2..4 have
a lower bound of zero but only form a secondary name when its corresponding
ID descriptor exists. All supplied numbers are guarded first, including an
unused or overwritten descriptor. Modern TIDNO without TID is ignored; old
TNO can form a name without TID. The sampled 99-command 500 build has no
numeric suffix parameters. The 555 CGINFO NO field indexes SEARCH/NAME/LSET results and is
not an alias for IDNO.

CGEND deletes the exact named image. Recursive deletion applies to an existing
group node ending in a slash, not an absent group prefix.

## Container and JPEG planes

**Observed.** All fields are little-endian DWORDs:

| Offset | Meaning |
| --- | --- |
| 0x00 | YSMV signature |
| 0x04 | Unused version |
| 0x08 | Signed frame count n |
| 0x0c | Signed alpha mode |
| 0x10 / 0x14 | Signed width / height |
| 0x18 | Signed FPS |
| 0x1c | Unused reserved value |
| 0x20 | n absolute offsets |
| 0x20 + 4n | n color lengths |
| 0x20 + 8n | n alpha lengths |

For each frame, alpha immediately follows the color segment. Each segment
independently XORs byte i with `0x10 + (i & 15)`. The key restarts for alpha.
Tables can alias frame data and unused trailing bytes are allowed.

Color uses the existing [game JPEG decoder](graphics.md), including baseline,
extended sequential, progressive, restart and native scanline handling.
Nonzero alpha mode decodes a one-component JPEG and copies its grayscale
bytes directly to alpha, without inversion or premultiplication. Other alpha
component counts cause a decode error: native finish rejects their unread
scanlines (`481: 0x48e857`; `500: 0x4790ef`; `555: 0x49269f`). The host returns an
error and keeps the last complete bitmap. Only mode exactly one sets the
native bitmap alpha flag.

Each successful color decode writes every RGBA pixel, with alpha initialized
to 255. A valid nonzero-mode grayscale mask then overwrites every alpha byte.
Previous bitmap alpha is never reused, including when the dimensions stay the
same. Mode zero therefore replaces an alpha-bearing bitmap with opaque pixels
and clears its native alpha flag. This also holds after a size change.

The alpha decode and alpha flag predicates differ in all three native versions:

| Version | Frame clamp / flag | Alpha scanline helper |
| --- | --- | --- |
| 481 | `0x45ab62..0x45abac` | `0x45b158..0x45b257` |
| 500 | `0x447318..0x447371` | `0x447908..0x447a08` |
| 555 | `0x4587c6..0x458810` | `0x458db0..0x458eaf` |

## Bounds and verification

**Host policy.** Input is limited to 64 MiB. Three complete tables, a positive
frame count, checked ranges and nonempty JPEG planes are required before
decoding. Container and JPEG dimensions obey the existing 8192-pixel side and
64 MiB RGBA limits. Alpha dimensions must equal the color dimensions. These
checks replace native unchecked reads and allocation failures. Version,
reserved and FPS values otherwise remain unrestricted.

**Observed (481, 500, 555).** The native loaders do not validate the signature.
**Host policy.** This reader requires YSMV.

Encoded bytes are shared, with at most one decoded frame cached per source.
Each frame decodes on demand; the reader never expands all frames. Scene
accounting includes shared encoded allocations and cached bitmaps. YMV commands
reject retained scene/global resources above 768 MiB. A replacement decode can
temporarily hold the previous bitmap, new bitmap, JPEG work buffers and alpha
mask. The retained limit does not claim to bound total process RSS.

**Checked.** The optional `ymv_games` test decodes 58 sources and 9,207 frames
from two installations. All 18,414 JPEG planes are eight-bit baseline color
or grayscale. Every RGBA frame contributes a digest to a per-installation
aggregate checked against an independent Pillow/libjpeg black-box reference.
This is not a new direct comparison against an executable JPEG 6b decoder.
The existing JPEG implementation retains its separately established integer
IDCT and upsampling verification. Synthetic fixtures are generated from
numeric inputs; game pixels and encoded planes are not stored in the repository.
