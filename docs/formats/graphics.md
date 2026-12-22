# Graphics and headless frames

Native addresses use the [build defaults](README.md#executables-behind-the-addresses).
In particular, unmarked euphoria/500 addresses refer to the disc build;
references to the update are marked 1.02.

`yuris render` runs from `SYSTEM_START` and writes a PNG at the title menu,
a dialogue checkpoint or a numbered virtual frame (`--at title`, `line:N` or
`frame:N`). Frames start at 1. The round in which the script ends is the last
frame. YSCF and the main-window `WINDOW SX/SY` and `SYSTEM SX/SY` commands
supply the output dimensions.

For `line:N`, the host selects New Game when no replay sequence is supplied.
A supplied `--choices` sequence starts with the title choice. Four-leaf needs
`--choices 1,1` to pass its opening choice.

## Image survey

**Observed.** The survey checked loose files and the first 80 decoded bytes of every member of each readable YPF. The header identified the actual codec and the presence of an alpha channel or transparency metadata. Every recognised image had the corresponding extension. The Rust test decoded each image completely. The sizes are the dimensions of the largest image by pixel area in each installation.

| Sample | YSTB | YPF archives | `.png` / PNG | `.jpg` / JPEG | `.gif` / GIF | `.webp` / WebP | Loose images | With alpha | Largest image | Decoded / failed |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|
| Erewhon | 481 | 17 | 4,488 | 0 | 0 | 0 | 4 | 2,457 | 1152×1860 | 4,488 / 0 |
| Four-leaf | 247 | 5 | 274 | 111 | 3 | 0 | 0 | 237 | 400×4977 | 388 / 0 |
| Eroge | 290 | 7 | 5,598 | 0 | 0 | 0 | 0 | 4,433 | 2750×600 | 5,598 / 0 |
| euphoria | 500 | 7 | 5,375 | 1 | 0 | 0 | 0 | 4,246 | 800×1441 | 5,376 / 0 |
| Maggot Baits | 481 | 9 | 5,554 | 0 | 0 | 0 | 0 | 2,426 | 2455×1535 | 5,554 / 0 |
| Fraternite HD | 481 | 9 | 3,859 | 0 | 0 | 0 | 0 | 3,048 | 1728×4588 | 3,859 / 0 |
| Neko-nin | 555 | 11 | 9,158 | 1 | 0 | 0 | 1 | 8,858 | 4000×3000 | 9,159 / 0 |
| Drapri | 555 | 9 | 11,514 | 1 | 0 | 0 | 1 | 11,251 | 4000×3000 | 11,515 / 0 |
| SACRIFICE VILLAINS | 555 | 7 | 1,450 | 0 | 0 | 9,091 | 3 | 8,136 | 2430×1520 | 10,541 / 0 |

**Observed.** The maximum width was 4000 and the maximum height was 4977. PNG images used RGB, RGBA, luminance, luminance with alpha, and indexed palettes. WebP included RGB and RGBA. The 38 remaining `.ypf`-named files had MPEG/ASF video headers or were one-byte placeholders. The image sweep found zero proprietary picture headers. The manual also lists BMP. It is covered by synthetic tests.

**Derived.** Decoding uses the signature, including when an asset was loaded with an explicit extension. The search order for an extensionless `CG FILE` request is PNG, BMP, JPG, GIF, WebP, then JPEG. The first four match the manual. The WebP slot covers extensionless requests in SACRIFICE VILLAINS. Each selected file is limited to 64 MiB. A checked `width × height × 4` must fit in 64 MiB and both sides must be at most 8192 before allocating output pixels. This accommodates the largest observed bitmap, 48,000,000 bytes decoded. PNG uses the `image` PNG decoder. YPF compression still uses the core's inflater.

**Observed and derived.** JPEG uses the engine's integer ISLOW IDCT, interpolated upsampling of chroma with half the horizontal resolution and fixed-point YCbCr conversion. Other sampling ratios repeat samples. The decoder handles sequential and progressive Huffman scans, restart intervals, grayscale, RGB and Adobe CMYK/YCCK. Four-leaf's scalar IDCT uses a ten-bit range-table index (`0x45f6cf`). The newer packed worker narrows with signed saturation before the level shift (Erewhon `0x4a4319–0x4a4423`). A game JPEG with four components takes the first `width` bytes of the CMYK scanline and copies each byte to RGB (Four-leaf `0x415cb4`, Erewhon `0x40f204`, Drapri `0x41a409`). The general image decoder returns converted RGB for CMYK inputs. Arithmetic coding, lossless and hierarchical frames, 12-bit samples and fractional sampling ratios are rejected. Bytes between segments are skipped. A missing EOI ends the file, while entropy data that stops early is an error. A file may hold 500 scans.

**Checked.** Isolated emulation compared 250,000 IDCT, upsampling and color conversion cases across nine executable builds. The host also matched the projected game output for 71 complete JPEGs per build, including 35 progressive and six CMYK/YCCK cases. All 114 JPEGs from the nine sample installations matched libjpeg ISLOW. The JPEG regression fixtures are generated from numeric inputs.

**Observed and derived.** The game PNG loaders set screen gamma to the single-precision representation of 2.2. The 8-bit color table rounds `255 × (x/255)^(1/(file_gamma × screen_gamma))` to the nearest integer. RGB and gray use it when the product differs from 1 by more than 0.05. GA and RGBA also use it inside that threshold. Indexed PNG uses it inside the threshold unless its tRNS entries are all 0 or 255. sRGB supplies file gamma 0.45455. The original accepts a later gAMA value from 45000 through 46000. Otherwise the first valid gAMA, sBIT or tRNS counts and later copies are skipped. sBIT needs one value per channel. tRNS needs a preceding PLTE with at least as many entries. iCCP and cHRM alone leave the output colors unchanged. The 16-bit path uses an input-indexed gamma table before discarding low bits, with its index width set by sBIT. Alpha keeps its original high byte. The pixel decoder expands Adam7 passes before these per-color operations.

**Observed.** Eroge calls `png_set_gamma` at `0x41830d` and euphoria 1.02 at `0x421741`. The Four-leaf, Maggot Baits, Fraternité HD, Erewhon and 555 PNG paths use the same gamma rules. For PNG tRNS, Four-leaf writes opaque pixels. Newer paths preserve the expanded alpha byte and leave the independent layer flag clear. A PNG with an explicit alpha channel sets that flag.

**Checked.** The host matched 68 synthetic PNG fixtures on 12 PE or DLL targets. The euphoria title draws `title/back` under the disabled `BTN.EXTRA` image at `(645,395)` with Normal mode and opacity 256. Both files have gAMA 45000. The background is RGB and stays unchanged. The button is RGBA and its color channels go through the table. This accounts for all 143 differing title pixels.

**Observed and checked.** The software BMP reader takes the fourth byte of positive-height 32-bit rows as alpha, including for BI_RGB (Four-leaf `0x4178de`, Erewhon `0x40df10`, Drapri `0x41a969`). It reads BGRA bytes without applying alternate channel masks. Six supported fixtures per build matched in ten builds. Pixel data starts at `bfOffBits`. The game loader rejects negative heights. Four-leaf and Eroge can pass them to native allocation. Their Rust path has the same bounds as the later versions. A 16-bit asset reaches no native pixel loop and can return uninitialized bytes. The game asset decoder reports an error for that depth.

## Layers and composition

**Observed and derived (555 software COPY2).** The explicit `:/W0/` source
selects the main canvas root. Drapri resolves it at `0x426171–0x42618d`
and refreshes its group bitmap through `0x425e04` before the copy. This root
is implicit in the host scene. When the window displays the whole main
scene, a standalone `COPY2` marks the whole source bitmap dirty
(`0x4261be-0x4261f5`), refreshes it, and copies the kept canvas. The refresh
preserves each worker's MM3 across layers and frames (`0x405fd4`, `0x406224`).
The full repaint stays pending for window painting after the tasks. The
main loop clears the dirty flags afterward (`0x404258-0x4043a8`, `0x410d30`).
Transparent group blending has
different rounding. The ordinary source rectangle rules still apply.
It preserves the destination's presentation fields. This covers the
software snapshot used for save thumbnails. Copies while `WINDOW CGID`
selects another root keep the existing group path and remain unverified.
Other root operations and device-backed copies remain unverified.

**Observed (247, 290, 481, 500 software COPY2), by static reading.** The older
handlers also redraw a layer set, such as `:/W0/`, as a whole before they copy
its bitmap (Four-leaf `0x417c60`, eroge `0x41bedf`, Erewhon `0x42be34`, euphoria
1.02 `0x4242e7`). Their save menus take the thumbnail this way, and several
picture transitions take a snapshot of the screen. The host composes the current
scene for the copy. The stored alpha bytes of that copy are not compared.

**Observed (247 and 290 COPY), by static reading.** That redraw comes before every
CGACT operation, so `COPY` from `:/W0/` also takes the current picture. `COPY` then
copies E, A, X, Y and the other fields of the image object (Four-leaf `0x41a2b5`,
eroge inside `0x41e3f5`). Z is in the list node, and an existing ID2 keeps its own
(Four-leaf `0x41903c`). The main canvas node has the default fields. The
`es.QUAKE` screen shake of both games copies the canvas to a top layer and moves
it. No other sample uses `COPY`, so the later versions share this rule unverified.

| Evidence | Behavior |
|---|---|
| **Observed**, manual and scripts in 247/290/481/500/555 | `CG FILE` creates or replaces the bitmap. Replacement retains layer attributes. An empty `FILE` creates a 1×1 bitmap. `X/Y` put it relative to its layer set. `Z` sets priority, `E` controls visibility and `A` is opacity in 0–256. Relative `X/Y/A` also appear in script operands. |
| **Observed and derived**, Four-leaf 247 | `CG FILE=""` allocates a 1×1 24-bit black pixel at `0x413b60–0x413bd4`. The alpha flag is cleared at `0x413b91`. With both `SX` and `SY`, `0x413037` allocates RGB storage, `0x413096` clears it to black, and `0x4130db–0x41316c` copies the overlapping 24-bit rows. `0x416360` builds row offsets. The result is black and opaque across the resized bitmap. The 247 choice script allocates its text surfaces at `yst00063.ybn:0x12bc`, then draws text at `0x274a`. |
| **Observed**, manual, 247/290/481/500/555 | IDs ending with `/` form layer sets. `SX/SY` on a set clip its children in the set's coordinates. The set's opacity applies to its composited pixels. `:/W0/` addresses the main canvas. `WINDOW CGID` can select another root. |
| **Derived**, 247/290 and 555 | An existing numbered layer can be referenced as `name.n` in older scripts. Four-leaf loads `CG` with `NO=1` and fades `CG.1` at `yst00056.ybn:0x16b8`. The 555 scripts also use `IDNO`. `LINT/LINT2` preserve user integers. Drapri registers button indices through `CG LINT2` and reads them through `CGINFO LINT2` at `yst00010.ybn:0x24`, including the title fade button. |
| **Observed**, manual and 247/290/481/500/555 | `COPY` copies attributes and pixels. `COPY2` replaces pixels at the destination. `SWAP` exchanges the nodes while keeping Z and position on each name. `SWAP2` also restores selected presentation fields as described below. Both create a missing second layer and insert both layers again among their equal-Z siblings, also when ID2 names the same layer. Without ID2 the engine reports an error (Drapri `0x428d63`, Erewhon `0x42ea6e`). 247 skips the insertion when both have the same Z (Four-leaf `0x418dc5`, Eroge `0x41e0c9`, Erewhon `0x42eda5`, euphoria 1.02 `0x426775`, Drapri `0x42be9d`). `X/Y/X2/Y2` select a source rectangle. `SIZE` uses nearest-neighbor scaling and `SIZE2` uses bilinear scaling. `RESIZE` adds or removes pixels at the margins. `RECTPAINT`, `RECTPAINT2` and `RECTPAINT3` replace RGB, alpha or RGBA. Outside 247, `RECTPAINT` also writes alpha 255 (Eroge `0x41f3fe`, euphoria 1.02 `0x427a39`, Erewhon `0x431215`, Drapri `0x42e27d`). The other two clear the alpha flag when they fill the whole bitmap with 255, and set it otherwise (Drapri `0x42e1e5–0x42e277`). `REVERSE` inverts RGB. `MERGE` and `MERGE2` composite pixels at the supplied offset. The latter also applies destination opacity to its pixels. |
| **Observed and derived**, Drapri 555 | The mode table includes normal, add, subtract, multiply, divide, screen, lighten, darken, difference, exclusion, overlay, color dodge, color burn, linear burn, hard light, soft light, vivid light, linear light and pin light in that order. `0x462275–0x462339` binds the unmasked rows. `0x4627a6–0x462d63` builds the channel tables. Neko-nin uses modes 7 and 8 in its movie-layer setup. Drapri uses mode 7 there. |
| **Derived** | RGBA uses straight-alpha source-over with the selected channel blend for overlapping coverage. Higher Z draws later. Layer sets have isolated scratch surfaces. The software renderer has independent bounds for image data, scene backing pixels and scratch pixels. The 768 MiB scene bound is checked after each change. An image is already decoded when it is inserted, so the scene passes the bound by at most one 64 MiB image before the render stops. |
| **Observed**, read-only REA/Ghidra, Four-leaf 247, Erewhon 481, Neko-nin 555 | Each parent keeps its children in a doubly linked list sorted by signed 64-bit Z, drawn from head to tail. Insertion compares Z only, not names, numbers or creation time. 247 inserts a new layer before the first equal-Z sibling (`0x41903c`), so it draws below them. 481 (`0x463044`) and 555 (`0x42bb30`) insert it after the last one, so it draws on top. Setting Z on an existing layer re-inserts it: 247 only when the value changes (`0x418fe4`), 481 (`0x42efe4`) and 555 (`0x42ba60`) every time. |
| **Observed** compare branch only, Eroge 290 (`0x4460a5`) and euphoria 500 (`0x44e460`); **inferred** for the rest | 290 inserts before equal Z like 247 and 500 after it like 481. The renderer applies the 247 rule for setting Z to 290 and the 481 rule to 500. Pixel-only replacements keep the layer's place, which is not checked against the engine. Making every version insert below equal Z changes the Maggot Baits and Fraternite HD titles and the SACRIFICE VILLAINS first line. |

**Observed.** An unmarked BGRA software row includes the stored fourth byte in the blend. Drapri's Difference and Color Burn workers iterate over every byte (`0x413ec0–0x413ed9`, `0x4154b8–0x4154d1`). The independent source Alpha flag controls selection of the marked worker. For an opaque output target, the host emits alpha 255 after drawing. That covers the TID rows too.

**Observed.** The modern software TID table applies layer opacity to the mask weight. Scalar rows use the mask's blue byte and preserve the target fourth byte. The separate unmarked Normal worker at opacity 256 uses each mask byte, including alpha, in its paired and tail loops (Erewhon `0x4032ff–0x4033d7`). `TA=256` sends that worker back to the scalar blue channel threshold (`0x403418`). The packed worker also reads the low bytes of MM1, which keep the first pixel of a pair until the next pair and across rows. The 290, 500 and 555 rows match the same rules in every tested build. The host uses these rows on an opaque output only. A member of a layer set draws into a transparent buffer and keeps coverage in its alpha.

**Observed.** Four-leaf computes the TID bias using an arithmetic right shift. Its packed Normal factor instead divides signed `TA` by two toward zero before broadcasting the word (`0x401cc1`, `0x401cd7–0x401ce7`). The packed worker groups four BGR bytes at a time. The tail uses the original signed `TA`. Both packed words wrap at 16 bits, and the upper word of each broadcast takes the carry of a negative value, for the factor as well as the bias.

**Observed (247, 290, 481, 500 and 555).** `SWAP2` restores X/Y,
visibility, opacity, mode, T and TA to the original names. The texture,
fixed transform, clipping, mask name and user integers move with the
pixels. The writebacks are Four-leaf `0x418e8d–0x418f76`, Eroge
`0x41e1e9–0x41e2f3`, Erewhon `0x42ee95–0x42ef55`, euphoria
`0x426799–0x426889` and Drapri `0x42bf8d–0x42c04d`. Four-leaf also
restores the old mask offsets and flags. It exchanges the two Z values
again at `0x418e8d–0x418eae` while leaving the nodes in their new list
positions. The next insertion scans the existing sibling order and tests
each node's current Z (`0x41905c–0x419071`).

The writeback offsets below are relative to each bitmap record, except
the linked node's Z fields in 247. Each X/Y entry starts a 64-bit value.

| Build | X / Y | E / A / T / TA / MODE | Other writebacks |
|---|---|---|---|
| Four-leaf 247 | `0x38 / 0x40` | `0x68 / 0x60 / 0x62 / 0x64 / 0x66` | Node Z `0x20`. Bitmap MX/MY `0x50 / 0x54`, inverse-alpha dimensions `0x58 / 0x5c`, flag `0x67` and ME `0x69`. |
| Eroge 290 | `0x248 / 0x250` | `0x269 / 0x260 / 0x262 / 0x264 / 0x267` | Byte `0x268`. Its consumer is open. |
| Erewhon 481 | `0x68 / 0x70` | `0x89 / 0x80 / 0x82 / 0x84 / 0x87` | |
| euphoria 500 | `0x248 / 0x250` | `0x269 / 0x260 / 0x262 / 0x264 / 0x267` | |
| Drapri 555 | `0x70 / 0x78` | `0xab / 0xa2 / 0xa4 / 0xa6 / 0xa9` | |

**Capture policy.** The engine accepts title input at any time. The renderer
waits for two equal completed scenes at different virtual timestamps. It
compares each layer's visibility, opacity, position, Z, clip and transition
state after the tasks at that timestamp finish. Several input tasks at one
timestamp cannot settle the title before its animator runs. More than 512
changing completed scenes is an error. Bitmap contents are not compared.
**Observed**, Drapri `yst00142.ybn:0x634`: `ES.TITLE.LOOPDIRECTION` lowers the
`ES.TITLE.TIP.FADE` button layers by 6 each title loop until they reach zero,
so its title frame is taken after that fade.

**Derived.** The render scene is the only layer state in a render run. `CGINFO` reads `EXIST`, `X`, `Y`, `SX`, `SY`, `E`, `A`, `Z`, `LINT` and `LINT2` from it. A missing layer reads 0 in every field, as in the text VM. On all 18 sample frames, every query that found no scene layer also read 0 from the text VM's layer table.

**Observed and derived (481 and 555).** `CGINFO COLOR` reads the CPU
bitmap's RGB at signed low-32-bit SET/SET2 coordinates. The result is
`0xRRGGBB`; source alpha, visibility, transforms and uploaded textures do
not affect it (Erewhon `0x43d992`). A missing bitmap returns zero. A point
outside an existing bitmap returns -1. The E-ris button scripts use this
query to recognize a gray 1x1 placeholder and clear it.

**Observed and derived (481 and 555).** `ERROR` changes per-command byte
flags, initialized to 1. NO and SET are ignored; 555 also ignores
COM_ALIAS, which the other command tables do not have. A missing explicit
CG IDNO without FILE or RID consults COM_CG (Drapri `0x425000–0x425035`).
With zero the command has no effect. A nonzero byte selects the diagnostic
path. The host reports that
case as an error. It does not suppress unrelated Rust errors. The other
command-specific diagnostic consumers have not been generalized.

## Text and Windows font selection

**Observed.** `FONT` supplies the face, sizes, colors, bold, antialias and draw mode to `CGACT TEXT`. Separate `CGACT TEXT` passes with a color change and an XY offset draw shadows. Neko-nin `yst00040.ybn:0x2e8–0x314` also sets `TEXT SET=1` for the outline pass. Four-leaf's `yst00067.ybn` draws onto `TX.MESW`. Later E-ris versions have separate window, backing and text-space layers.

**Observed.** Read-only REA/Ghidra traces for Eroge and Erewhon locate the glyph `CreateFontIndirectA` calls at `0x4060e1` and `0x44508c`. Their `LOGFONTA` initializers use `GlobalAlloc(0x40, 0x3c)`, so fields start at zero. Both call sites set width to zero, copy the requested face and pass the current glyph height. Non-bold is weight 400 and bold is 700. `lfPitchAndFamily`, `lfQuality`, `lfOutPrecision` and `lfClipPrecision` remain zero in this path. Eroge sets `lfCharSet=128` (`SHIFTJIS_CHARSET`) at `0x44916d`. Erewhon sets `lfCharSet=1` (`DEFAULT_CHARSET`) at `0x4673a4`. Static checks find `128` in Four-leaf (`0x43221d`) and euphoria (`0x452b2b`). Neko-nin (`0x46ca40`), Drapri (`0x46b44c`) and SACRIFICE VILLAINS (`0x46c69c`) use `1`. Maggot Baits and Fraternite HD use the Erewhon font profile. The separate `CreateFontA` call for a native child control is outside the dialogue path.

REA records for Eroge `ev_0f58eb9988a17cbfac181e7638195811d807515cb15e090abab51a087b759cc0` and `ev_be1fb67f4aa9c4e1f6cda0ae98a5fe59731eb5cc16409fb95c44c636692eba84`. REA records for Erewhon `ev_346d7fbd9402473f0cc94abedf729698cfc32302e750a488b7587c5f6149a181` and `ev_be3275f67201a0860e754151433553f37ec352a1841ee72df828ea469b87db1f`.

**Observed.** The caller passes four times the requested height in Four-leaf at `0x4222ab` and Eroge at `0x405d96` (REA `ev_9fc32068ab606b5bf4f03a9a8f9b8ab49fd30ffcf9f4ad16a27454896e63fccf`). Four-leaf's glyph path keeps weight 400. In euphoria the calls at `0x4364da` and `0x436736` use one and four times FONT SX. Erewhon at `0x444a94` and the 555 samples use the same choice in one call. The glyph antialias flag selects the four-times path.

**Derived.** The host searches `%WINDIR%\Fonts`, then the current user's `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, by family or full face name, including names in TrueType collections. It indexes the names once per run. If the requested face is missing on Windows, it uses the engine's `LOGFONT` fields with `CreateFontIndirectW`, selects that font into a compatible DC, and reads the selected name with `GetTextFaceW`. It opens the selected face's installed file to validate the mapping. Windows GDI then draws the monochrome glyphs for the pixel compositor. On the Windows reference machine, Eroge's `HG丸ｺﾞｼｯｸM-PRO` resolves to `MS PGothic`. `--font-substitute requested=installed` explicitly chooses an installed face. The ordinary CLI searches the Windows font folders on every platform. Without accessible font files it fails at the first text draw. A frame that draws no text needs no font. The text mode keeps running without fonts: there `FONT NO` selects nothing, `FONTINFO` reports no fonts, an empty name and language 1, and measurements are zero. Each run prints the names and where the mapping came from. The real-frame regression pins the resulting face alongside the raw RGBA hash.

**Observed.** The engine repeatedly clears a 1-bpp DIB to white and draws one black CP932 glyph into it. The glyph height comes from FONT SX. For antialiasing it is four times SX. Four-leaf and Eroge use the four-times height even when antialiasing is disabled. The script still supplies the destination SX/SY and the pen position.

| Script version | `CGACT TEXT SET` | Alpha from 4 × 4 samples | Font banks and colors |
| --- | --- | --- | --- |
| 247 | One stamp at the pen. | `min(255, 16n)` and the 247 inverse-alpha compositor. | One bank, square SIZE and one color. |
| 290 | Zero draws one stamp. A nonzero radius draws the nine surrounding positions, including the pen. | `min(255, 16n)`. | One bank. AA with a nonzero DRAWMODE interpolates COLOR to COLOR2 vertically. |
| 481 | Zero draws at the pen. Negative values and one through ten draw nine stamps. Eleven and up draw three stamps with radius SET minus ten. | `min(255, 18n)`. | Eight banks, two colors, nine gradient modes and four rotations. |
| 500 | Zero draws at the pen. A nonzero radius draws nine stamps. | `min(255, 16n)`. | Eight banks and implicit vertical gradients. |
| 555 | Sacrifice uses the 481 offset rules. Neko-nin and Drapri draw a five-stamp cross in the lower nonzero range. | `min(255, 18n)`. | Eight banks with the 481 gradient and rotation fields. |

**Derived.** The Windows host draws to a compatible memory DC. It translates the script's CP932 glyph to UTF-16 before calling GDI. In a probe on Chinese Windows, passing the same bytes to the ANSI drawing call garbled 481 text using DEFAULT_CHARSET. The Unicode call preserves the script's characters and still passes the recorded LOGFONT charset to font selection. Antialiasing and composition read the monochrome bits. Each stamp checks its own rectangle against the destination. The renderer uses the bank selected for that command and draws into ID. The default face is looked up by its CP932 names. In an original engine under another code page none of them matches and the search ends at the first record, usually `System`. A comparison run keeps that record for FONTINFO and draws with MS Gothic, the face on a Japanese system.

**Observed.** A raster row is read for each destination row `y`. With `ratio = trunc(100 × SY / SX)`, 481, 500 and 555 read row `400y / ratio` with antialiasing and `100y / ratio` without. 247 reads `4y`, or `4y + 3` without antialiasing (Four-leaf `0x403834–0x4038cf`). 290 reads `400y / ratio` when antialiased and composed, `4y` when antialiased only, and `4y + 3` otherwise. 290 stops at row `4 × SX` in the composed path. 500 stops at `4 × SY`, or at SY without antialiasing.

**Observed.** A lead byte takes two bytes even at the end of the string (Erewhon `0x42da60–0x42da86`). 247 gives an opaque layer its transparent alpha plane before it looks at SETSTR (Four-leaf `0x41899c–0x418a1c`), so an empty string does it too. 247 does not move the pen past a character outside the layer.

**Observed.** FONTINFO reads the base style for COLOR, COLOR2 and the version's size fields. A nonzero FONT BNO leaves that style unchanged. The 481 base record starts COLOR2 at −1 even though the drawing bank starts white. On Windows NUM, NAME and LANG read the results of two EnumFontFamiliesExA passes. The callback preserves record order and duplicate names. LANG is zero when the original ANSI script label matches the engine's CP932 bytes for 日本語. On a Japanese system that is every record with the SHIFTJIS charset. NAME and LANG use a one-based NO. The FONT setter range-checks from one and passes the value to its zero-based table setter. The last permitted value leaves the prior selection in place.

**Observed.** FONT operators start from the base style, also when BNO selects another bank. `+=` is limited from above only, `-=` from below only, `*=` and `/=` from both sides. A division by zero or an unknown operator stores the base value (Erewhon `0x443e84–0x44466f`). FONTINFO X and Y measure the first character. A fixed-pitch face gives SX or half of it, and SY (SX in 290 and 500). A proportional face gives a quarter of the ink extent plus four, limited to that size. The height runs to the last ink row in 247 and 290, whose rasters are bottom-up. In 481, 500 and 555 it runs from the first ink row to the raster's end (Erewhon `0x444ccf–0x444d33`, euphoria 1.02 `0x436772–0x4367d5`). An empty string measures as one byte. **Inferred:** its glyph has no ink.

**Observed.** `CGACT TEXT` adds the same measured width to the pen after each character. The width mode is the pitch of the selected catalog record, which the enumeration callback stores from `lfPitchAndFamily & 3`. Fixed pitch gives the fixed width, variable and default pitch give the ink width, and the remaining value gives at most four pixels. `FONT NAME` selects a record by exact comparison of its ANSI name. Callback and measurement in each build: Four-leaf `0x4020c4` and `0x422280`, Eroge `0x4035b4` and `0x405d69`, euphoria `0x403568` and `0x4365ad`, Erewhon `0x4038fc` and `0x444a54`, Maggot Baits `0x4038fc` and `0x4445b4`, Neko-nin `0x4038fc` and `0x4420cc`, Sacrifice Villains `0x4038fc` and `0x442290`, Drapri `0x4038fc` and `0x441fd8`. Drapri adds the returned width to the pen at `0x427e01`.

**Derived.** Windows lists a face under its name for the system language. On a system with another code page a CP932 `FONT NAME` such as `ＭＳ ゴシック` matches no record in an original engine, while a Japanese system lists that face under the same name. Scripts save a face with FONTINFO NAME and select it again later, so a missing record changes the text to another face. Font menus list the records whose LANG is zero and stay almost empty. The host therefore builds the list that a Japanese system would give. Each record gets the family name that its font file stores for Japanese, or the English one, in CP932 and cut at 31 bytes. LANG is zero for the SHIFTJIS charset. The record order stays that of this system. Comparison runs use the unchanged list, because the recorded engine ran with it. The host draws the requested face with the pitch of that face's own record. Only the width mode changes: the selected record stays, and FONTINFO NAME and LANG still report it. A record belongs to the face when both names select the same installed font file and collection index. The default face and `--font-substitute` faces take their pitch the same way. Drapri's recorded frames confirm the fixed advance: a name drawn in MS Gothic moves each double-byte character by the full SX.

**Derived.** In 481 and 555, BLUR5 filters alpha horizontally and vertically and truncates after each pass. The observed 481 and Sacrifice paths use clipped box windows. Neko-nin and Drapri have weighted workers. Their clipped windows restart at the beginning of the weight table. X, Y, X2 and Y2 are 32-bit values that the engine moves into the source one by one before it forms the rectangle (Erewhon `0x42c2f1–0x42c56c`). The host recognizes the worker in the executable's code without loading the executable. The 555 recognition includes the glyph call following the first outline stamp, which distinguishes the game worker from the 481 installer bundled with Neko-nin.

**Observed (per executable).** Drapri and both Neko-nin builds use the
five-stamp cross outline and weighted BLUR5. Sacrifice Villains uses the
nine-stamp outline and coloured box BLUR5. Erewhon and Fraternite HD use
the coloured box; Maggot Baits uses the black box. These are independent
behaviors, not consequences of the shared YSTB version.

**Observed.** Cropped BLUR5 writes with the source X/Y and source row stride.
The visible output is the prefix at the crop's dimensions. The worker does not
clear it, so the engine leaves other positions as allocated. The host starts
them at zero and drops writes past the prefix. This was checked separately in Erewhon
(`0x433f80`), Maggot (`0x433d60`), Fraternite (`0x433f80`), Neko-nin
(`0x4310c8`), Drapri (`0x4317e0`) and Sacrifice (`0x431a7c`). Erewhon's
second pass forms `Y * source_stride + X * 4` at `0x4342d6–0x43437e`.

**Derived.** Fixed SIZE2=1 for 481 and 555 takes a signed start, inclusive end and target extent in hundredths. It interpolates straight RGBA and retains the original alpha flag. Drawing starts after the last negative source index and ends before the first index past the source (Erewhon `0x418ef3–0x418f54`). The integer operands feed the same worker after multiplication by 100. In 500, the starting fraction always goes into the scaled numerator. Its SSE path (`0x40c010`, rows at `0x448864` in 1.02) also sharpens the Y weight, which no other engine does. The path without SSE is at `0x40b4bc`. A negative projected position can set destination Y to zero and trim the source and destination sizes. Sacrifice does this for the opening bars. The original can read allocation padding next to the last image row. The host uses zero beyond the available backing pixels.

**Derived.** The 290, 481 and 500 E-ris tasks read the text and flag pairs `$59/$60`, `$122/$123`, and `$70/$71`, respectively. For the render host, `WORD` and the string-print opcode feed those pairs. The VM applies the 247 `RETURNCODE` producer/consumer scheduling rule to those tasks. The 555 titles with `es.ScenarioAddText` already populate a script queue. The 555 script bundle with inline `WORD` uses the modern pair. The 290 render clock advances during CPU polling, which lets its text task progress when it does not yield at `WAIT`. The terminal VM keeps its own scheduling and dialogue output.

**Observed.** Erewhon and Maggot Baits lay out the first message in `es.TX.BUFSET.XY`. The task reads the text layer's `CGINFO SX/SY` through `es.BT.SXY.GET`, including when the layer is disabled. It reserves 40 horizontal pixels. Its wrap check uses the current X, the inset, two character advances and spacing. The script applies punctuation rules and supplies each glyph's coordinates to `CGACT TEXT`.

| Sample | Text layer | `CGINFO` size query | Wrap comparison | First message |
|---|---:|---|---|---|
| Erewhon | 790 × 170 | `yst00004.ybn:0xe0/0xe4` | `yst00042.ybn:0x1798` | 6 glyphs on one row at Y=57 (`yst00043.ybn:0x184`) |
| Maggot Baits | 860 × 650 | `yst00000.ybn:0x307c/0x3080` | `yst00029.ybn:0x1784` | 26 and 22 glyphs at Y=55 and 94 (`yst00030.ybn:0x154`) |

**Observed.** The engine's glyph routine calls `TextOutA` in Erewhon (`0x444a54`, call site `0x444a94`) and Maggot Baits (`0x4445b4`, call site `0x4445f4`). Each uses the lead-byte table to pass one CP932 character in one or two bytes. The bytecode supplies the line breaks. REA/Ghidra records for Erewhon `ev_c5a1c95298cbd62535cdbad4949f46156bc679e8b3d62b10783100d279091eb2` and Maggot Baits `ev_cad531ff93618a64873c4eefe304521284da8da1645be6a599c49a2cb839b158`.

**Observed in the VM trace.** Both text tasks have placed their glyphs by the first `WAIT FRAME=1` after `es.TX.CLICK.PRE`. The text layer is disabled at that wait (`yst00020.ybn:0xa0` in Erewhon, `yst00007.ybn:0xa0` in Maggot Baits). The next scene iteration applies `CG E=1` (`yst00003.ybn:0x1ec` and `yst00000.ybn:0x8cc`, respectively). The same wait then sees the enabled layer with one copy of the first `WORD` in the glyph draws.

**Derived.** The renderer captures at a recognized click wait after the requested record. For a click queued by the text task, it lets the scene task return to that wait before taking the frame. The VM holds input during this iteration. Layer visibility, wrapping and glyph placement come from the running scripts. The display can include the rest of that script page.

## Native text output

**Observed (247, 290, 481, 500).** The native text object starts with
`OUTPUTMODE=1` and `AUTORETURN=AUTOPAGE=AUTOCLICK=1`. Mode 1 consumes the
engine's text stream into the CG bitmap selected by `TEXT ID`. Startup has
no bound CG and creates no window or background bitmap. All six
`OUTPUTMODE` sites in the nine complete script sets pass literal 0. The
555 command tables and text objects have removed this built-in consumer;
they retain the text buffers used by E-ris. Initializers are Four-leaf
`0x4303e0`, Eroge `0x445c34`, Erewhon `0x4619c8`, euphoria `0x44d6f4`, and
Drapri `0x465738`.

The other initializers were checked in their own executables: Maggot
Baits `0x46161c`, Fraternite HD `0x461b0c`, Neko-nin `0x465ee4`, and
SACRIFICE VILLAINS `0x465af8`. The latter two have the simplified 555
object, without the old mode, automatic-control or CG-binding fields.

**Observed.** The body and flags are separate streams. `WORD` preserves
its bytes and appends `1` or `2` per CP932 character. Expression output
substitutes ASCII space for single bytes outside `0x20..=0x7e`; CP932 pairs
and the E-ris EF controls remain intact. `RETURN`, `PAGE`, `CLICKRETURN`,
`CLICKPAGE`, and `CLICK` append R/P/r/p/C without body bytes. These controls
require the full integer value 1. The consumer treats r/R and p/P alike.
In a nonzero output mode, `RETURNCODE` adds enabled automatic controls in
C, R, P order. It then appends E and suspends the producer in every mode.
Output mode stores the operand's low byte.

**Derived.** `CLEAR` resets stream counters and saved character records;
it preserves the pen and bitmap. PAGE clears pixels and resets the pen.
The 247 CLEAR helper only acts after its clear flag is armed. Later
layouts explicitly arm it for `TEXT CLEAR=1`. The 247 handler processes
RETURN/PAGE before CLICK. The other three layouts process CLICK first.
CLICK in a nonzero mode yields one frame before later controls or automatic
settings in that command are applied. It does not wait for the text
(481 `0x45513b`, 247 `0x42997f`). An expression above 1024 bytes is an error
in all five inspected versions. Text with no bound CG never finishes; a frame replay reports
that instead of waiting.

**Observed.** Each character saves its dimensions and colours. The
290/500 records also save DRAWMODE; BOLD and AA stay current. The 481
records save GRADATION, ROTATION, and BOLD; DRAWMODE and AA stay current.
The selected face stays current in all four layouts. WAIT is saved per
character, with single-byte delays divided by two toward zero. The saved
16-bit delay is sign-extended before the unsigned uptime comparison.
Elapsed time uses 32-bit wrapping subtraction.

**Derived.** The consumer retains the two-pixel bounds checks and the
native CP932 kinsoku tables: 23 closing/small characters, three opening
characters, and the exclamation/question pair. The earlier band begins
at three cell widths in 247 and four in 290/481/500. The pair checks the
flag two positions ahead. The opening-character branch indexes saved
heights by the body-byte cursor. This indexing is preserved. Layout
entries are `0x402eb0`, `0x404970`, `0x404c48`, and `0x404954`, respectively.

**Observed.** Default click indices are `[1,13,0x3ff,0x3ff]`; skip indices
are `[17,0x3ff,0x3ff,0x3ff]`. They select the 1024-entry key-counter table.
TEXT can replace all eight indices. A zero operand selects `0x3ff`.
Skip counters above zero are checked before parsing. Click counters
equal to one and skip counters above zero are checked after parsing.
Ordinary clicks therefore enable fast output after that parser pass.

Legacy `TEXT NO` binding retains a diagnostic. None of the nine complete
script sets uses it. Exact producer-resume behavior for other nonzero
output modes remains open; the sample scripts select 0 and the old
startup mode is 1. Native numeric expression formatting remains open.

**Observed (247, 290, 481, 500 disc, 555 Drapri).** `_` rejects a source
longer than `0x400` bytes. It also rejects a text write
cursor plus source length of `0x1ffe` or more, before checking the source limit. The checks
are at `0x42aa97/0x42aab3`, `0x43b837/0x43b843`,
`0x4580be/0x4580ca`, `0x444989/0x444995` and
`0x455c3a/0x455c46`, respectively. The native instruction slices agree on
35 boundary inputs, including simultaneous violations and an empty source
at the buffer limit. `WORD` retains its separate inclusive `0x1ffe` limit.
These checks do not establish equivalence of expression formatting or the
full text-consumer state machine.

**Observed (247).** The string-expression formatter at `0x428b90` calls
the string reader at `0x410018`. Its `strlen` call at `0x4100a9` stops at
the first NUL. Both length checks use that prefix. An empty expression can
therefore follow 8189 text bytes. The output loop at `0x42aadb/0x42aade` copies a
CP932 lead byte together with the following byte, even when that byte is
the formatter's terminating NUL. For a formatted source `82 00`, length is
1 but the stored cursor advances by 2. Appending `41` then stores
`82 00 41 00`; a subsequent C-string consumer still sees only `82`.
The complete literal formatter was executed with all three native copy
dispatch targets. The output slice and CRT length consumer were checked
separately; the full task/text-consumer chain remains open. The other
versions' full formatting chains remain outside this observation.

## Windows desktop

The offline oracle accepts `--window-activity` with two tab-separated columns:
input frame and the observed signed activity byte of the main window. Existing
rows remain immutable when input is refreshed. With this input, a registered
main window's `WINDOWINFO ACTIVE` requires an activity observation for that tick.
A recorded missing window still returns zero. Without this input, existing
oracle queries keep their previous behavior.
In Drapri 555, `0x458182` reads this byte at window-object offset `0x2a8`.

**Observed (481 and 555).** The main window begins with the YSCF logical
size. `WINDOW SX/SY` change the logical canvas. `WSX` and then `WSY`
resize the client using the canvas aspect ratio. Erewhon reads logical
size at `0x45a229–0x45a267`, client size through `GetClientRect` at
`0x45a1ac–0x45a213`, and position through `GetWindowRect` at
`0x45a27e–0x45a2eb`. The resize handlers start at `0x4584c0` and
`0x45869b`. Drapri has the same queries at `0x457d6a` and
`0x45d6af`. In Erewhon `0x45dd21–0x45dd35` records the current work-area
size and display index. The startup script clamps `WSX/WSY` against the
width and height slots at `yst00024.ybn:0x384–0x398`.

**Observed (481 and 555).** A secondary slot requires `CAPTION` to open.
`WINDOWEND` hides that window and retains its slot and script `E` value
(Erewhon `0x459e64`, Drapri `0x457ce4`). Close mode 0 records a script
request. Mode 1 confirms with a native dialog. Mode 2 quits. Mode 3 closes
only a secondary window. The 481 and 555 message handlers write the
script request at `0x45cb49` and `0x45d51b` respectively. The original
script can clear it and run its own confirmation path.

**Observed (481, 500 and 555).** Mode 0 lets the script handle the
minimize button. Erewhon writes window index plus one to `@118`
at `0x45cbc5` and tests `MINMODE` at `0x45cbca`. Drapri does the
same at `0x45d597–0x45d5a2`. A nonzero mode permits the OS action.
euphoria sets its `@66` latch to one only when mode 0 blocks the
action (`0x449758–0x449775`). The script can clear these latches.
Erewhon uses a separate `@117` latch for the maximize button.

**Observed (481 and 555).** `WINDOW MAXIMIZE` is a toggle. Erewhon's handler at
`0x4590a0–0x459107` and Drapri's at `0x456abd–0x456b21` test
operand presence and post maximize or restore based on the current state. It does not read the operand's
value, so an explicit zero also issues the toggle. `MAXMODE=0`
blocks the resulting maximize action and records the request.
`WINDOW MINIMIZE` reads its numeric value and takes the restore path
for zero. Erewhon minimizes and hides at value 1 and minimizes at 2
(`0x458ff0–0x45909b`, `0x459377`). Drapri minimizes at 1 and
minimizes and hides at 2 (`0x456a4e–0x456ab8`, `0x456d82–0x456dda`).

**Derived (481 and 555).** The Win32 host keeps the logical canvas and
the real client separate. It presents the shared software scene in a
centered viewport and maps pointer coordinates using signed integer
division. `WINDOWINFO` reads the client and frame rectangles, current
display and native active, minimized and maximized states. The main
canvas size is shared by `SYSTEM SX/SY`, `WINDOW NO=0 SX/SY`,
presentation, `WINDOWINFO` and group bitmap operations. A secondary
window keeps its own canvas. `FULLSCREEN`
uses a borderless monitor-sized window on this host. The native 481 path
at `0x459dfd → 0x41c42c` also changes the display mode.

**Observed (481 and 555).** The `SYSTEM BACKGROUNDEXEC` write checks
the main window's active flag. Erewhon branches past the write at
`0x451b48`; Drapri has the equivalent at `0x44f9a8`.

**Host presentation.** A memory DC holds the scaled image and its black
bars. The paint handler copies the completed client in one `BitBlt`.
A busy image buffer leaves the previous frame up. Repeated requests for
the same size, position or frame style avoid moving or resizing the HWND. The paint regression
invalidates a real window with erase enabled. It counts its
`WM_PAINT`, `WM_ERASEBKGND`, frame blits and any `FillRect` targeting
the window DC. Fills of the memory DC are allowed.

**Observed; deliberate difference.** Initial client sizing differs within
555. Drapri's main-window creation at `0x457523..0x45758b` limits each axis
to the work area. Neko-nin disc `0x4574ed..0x457533` keeps the requested
size and centers it even when it extends off screen. A 3000x2000 request
in a 1920x1040 work area becomes 1920x1040 in Drapri and stays 3000x2000
in Neko-nin. The host reserves room for the frame and fits the initial
client while preserving aspect ratio. This deliberately avoids cropping
or placing the initial window off screen. Initial window sizing still
uses `Viewport::fit`.

**Observed (native scaling mode 0).** The oversized-buffer limiter in
Drapri `0x4127ed..0x412816` uses the whole display limit; Neko-nin disc
and Steam `0x413161..0x41319e` halve both limit axes. With a 1920x1080
limit and a 1921x1080 request, these spans produce 1920x1080 and 960x540.
This is a presentation-buffer size, separate from the window's logical
SX/SY. `SYSTEM` updates the logical fields before calling the scaler;
`WINDOWINFO SX/SY` reads those logical fields. `MOUSE X/Y` uses the buffer
dimensions in its coordinate scaling, so the difference can affect a
script's pointer warp as well as the picture.

**Observed.** Drapri and both Neko-nin builds default to
scaling mode 1. All seven checked sample settings files store zero at
`yscfg.dat:0x1c`; each checked reader maps that setting to mode 1. The
555 desktop host now reads this setting for fullscreen scenes. File values
0, 1, 2 and 3 select contain, cover, stretch and original size. Rendering,
pointer conversion and cached repaints use the same centered rectangle.
Maximized windows always contain the canvas. Older hosts retain their fit
policy. The settings file is read at startup; the host does not rewrite it.

**Observed (Drapri).** The original settings program writes the 32-word
file. Its output was fed to the original reader `0x466574` and calculator
`0x412774` at a CRT checkpoint. Four modes across eight positive-dimension
cases matched the host's sizes, including odd dimensions, covering beyond
the client, display caps and maximization. Cover skips the cap; other modes
replace both dimensions when either exceeds it. These were function probes
with synthetic geometry, not fullscreen image comparisons. Overflow cases,
other games' nondefault settings, movie placement under these scene modes
and the Neko-nin oversized-buffer difference remain outside this check.

**Observed; deliberate difference.** Drapri's presenter `0x45e7a8` can
leave its main-window centering offset in globals `0x8721fc/0x872200`.
Its direct nonzero stores are `0x45eaba/0x45ead1` and
`0x45eb01/0x45eb18`, behind main-window fullscreen/maximize scaling.
The constructor at `0x466d38` stores window numbers 0..3 in the record;
the test at `0x45e8e5` reads that number. A later secondary-window paint
can therefore inherit the main window's remaining offset. Neko-nin's
presenter `0x45e764` clears it for a secondary window, as does Sacrifice
Villains `0x45eb38`. MOUSE also reads these shared offsets. Drapri's
leftover offset is an original flaw that the host deliberately does not
reproduce: each host window keeps its own viewport. Indirect stores and
the complete native frame ordering remain open.

**Observed and derived.** Pointer warps preserve native version differences.
247 and 290 use client pixels directly. 481 and 500 add the viewport offset
without scaling. 555 adds that offset before signed low-32-bit scaling.
An omitted axis retains its client pixel. These operations do not clamp
to the viewport and need not invert the coordinate getter.

**Observed and derived (481 and 555).** Caption buttons, movement and OS
edge snapping use DefWindowProc. Only F10 and Alt WM_SYSKEYDOWN are
filtered; other system-key and system-menu messages retain default
handling. Native movement can enter the OS modal loop. WM_SIZING maintains
the main canvas aspect ratio. The CRT sets the x87 to 53 bits (Drapri
`0x473fce`, Erewhon `0x46ff8e`), so the host computes in f64. Secondary
windows are unconstrained (Erewhon `0x45d910`). This 481/555 observation
does not apply to the default 500 renderer, whose main thread is PC24;
see [the VM precision rules](vm.md#default-version-500-precision).
The game clock ignores
caption movement unless a 555 script asks for it (`PRODUCT COM=20011`).
While the lock screen or a UAC prompt has the input, Windows denies the
cursor position. No version tests the result of `GetCursorPos` (`0x42537b`
in 247, `0x4327bd` in 290, `0x44bfe9` in 481, `0x43a9e7` in 500 1.02, `0x449671`
in Drapri 555). The host keeps the last position it read or set.

**Observed and derived (247, 481, 500, 555).** `CGINFO ONMOUSE` returns
the RGB pixel and `ONMOUSE2` returns alpha. The query returns `-1` outside
the image. A transparent pixel can return `0` for alpha. The 481 sampling
branches are at `0x43d2b5`, `0x43d3be`, `0x43d6f3` and `0x43d7b8`.
Four-leaf reads `ONMOUSE` in the option loop at `yst00063.ybn:0x15e6`.
The desktop reads the queried bitmap at the pointer or `SET/SET2`
coordinates, including numbered layers and parent-group offsets. Ordinary
cursor shapes follow the manual.
[MOUSE](https://yu-ris.net/manual/yu-ris/html/system/mouse.html) · [WINDOWINFO](https://yu-ris.net/manual/yu-ris/html/window/windowinfo.html)

**Observed (247, 290, 481, 500, 555).** Cursor auto-hide starts on, with a
2500 ms interval and a visible cursor (Four-leaf `0x47f2b4`, `0x47f2b8`,
`0x47f2ac`; Drapri `0x59b79c`, `0x59b7a0`, `0x59b794`). While it is on,
555 starts the interval on every input round (Neko-nin `0x410bba`,
Sacrifice `0x410132`). Earlier versions start it only on a round whose
any-key counter is positive (Four-leaf `0x405766`, Eroge `0x406a66`,
euphoria `0x410172`, Erewhon `0x41a956`, Maggot `0x41a7c6`). Their cursor
therefore hides after keyboard play, not while the mouse rests. Releasing
the key leaves the interval running. `INPUT KEY=0` skips the keyboard
update, so the counter keeps its last value (Four-leaf `0x405704`, Eroge
`0x4069d4`). A key held at that moment keeps starting the interval; the
host keeps the any-key state from its last keyboard round for the cursor.
While the interval runs, leaving the client area, or an event selected
by `MOVE/CLICK/WHEEL`, stops it and shows the cursor. Without an interval
the engine skips these checks (Four-leaf `0x40579d`), so a cursor hidden
by `INPUT MOUSE=0` stays hidden outside the window. While a fullscreen
menu bar is open at the top edge, every round also stops the interval
(Four-leaf `0x47f2dc`, set in `0x405ba8`; Eroge `0x4b071c`, Erewhon
`0x5b6754`, Neko-nin `0x59cc8c`). The host does not model that separate
fullscreen bar window; it attaches fullscreen bars to the main window.
`MODE=0` and `MODE=2` also stop it. `MODE=1` shows a hidden cursor only
when no interval is running (Four-leaf `0x425230`). Other modes are
ignored.

**Observed and derived (481 and 555).** WINDOW A stores a signed low-32-bit
value; its query returns that value, initially 256. The Win32 alpha byte
only clamps the upper bound to 255. E stores a signed byte. ACTIVE and
FULLSCREENBUTTON require exactly 1. WINDOWINFO uses native field priority;
unsupported fields leave LET unchanged. Main fullscreen state is shared.

**Observed and derived (555).** Custom cursors snapshot CPU BGRA pixels
with low-16-bit HX/HY hotspots. REGIONID tests nonblack RGB, ignores alpha,
excludes the last row and rejects a 2000th run. DRAGID tests live CPU RGB
at the cached logical point with parent offsets. INPUT PAD polls up to 16
WinMM devices with the native axis thresholds and 32 buttons per device.
These counters occupy the indexed input table above the keyboard slots.

**Observed and derived (555).** FPS stores a signed 16.16 period. SKIP
uses its low bit and the native lag gates to defer presentation without
discarding a dirty frame. DIALOG INPUT opens the native edit template with
Unicode calls. The text is CP932 on both sides, whatever the system code page;
INPUT presence selects it even when its value is zero. LET receives 1 and
LETSTR receives the edit bytes independently. A positive INPUTLIMIT limits
typing, but does not truncate DEFSTR. The 290 template has different widths.

**Open.** Exclusive display-mode switching remains outside the host.
Nondefault viewport modes and the native menu tree are not exposed here.
DRAGID currently resolves a scene key again; native object identity across
CGEND and SWAP needs further work. A cancelled INPUT with LETSTR has an
uninitialized native string buffer. The host reports that unknown path
instead of inventing an empty result.

## Software fades and masks

**Observed (four additional builds).** Each executable's own CPU selector,
product initialization and software blend initialization were executed on
synthetic memory before reading its MODE tables. The four consecutive tables
are unmarked, marked, unmarked TID and marked TID. Each occupies 160 bytes.

| Build | First table | Compared with | First reference table |
| --- | --- | --- | --- |
| Neko-nin Japanese disc, 555 | `0x793440` | Drapri 555 | `0x7899a0` |
| Sacrifice Villains, 555 | `0x78afc0` | Drapri 555 | `0x7899a0` |
| Maggot Baits, 481 | `0x7ad980` | Erewhon 481 | `0x7ac260` |
| Fraternité HD, 481 | `0x7ad880` | Erewhon 481 | `0x7ac260` |

Each build has 133 assigned slots and 27 unassigned slots, including MODE 19
and the unused full-opacity marked TID entries. The 133 reachable row functions
per build match the reference after address fields are accounted for: six
are byte-identical and 127 have relocated addresses. Reachable direct and
resolved CPU-pointer callees are included in this MODE comparison.

**Comparison method.** Function bytes retain constants, stack offsets, internal
branches and intervening bytes. Only 32-bit memory displacements that point
inside the PE image and external relative control-transfer fields are masked.
This is an explicit address-field comparison, not a claim that the on-disk
files or PE relocation sections are identical. Each build's 22 numeric
product/blend writer spans are separately byte-identical to its reference.
Five TID table profiles, three glyph lookups and the CRC table also match
per build. The TID profiles include signed precision endpoints and the hard
cutoff. Coverage of data is separate from code-address normalization.

Other effect, glyph, resize and numeric entry spans were listed by address and
compared separately. Their differing instructions retain the per-build native
comparisons already performed; same-version labels are not substituted for
those results. Math precision limitations and allocation overruns below still
apply. Family entry-span comparisons alone do not establish callee equivalence.

**Open (additional build audit).** CG name normalization in Drapri's
`0x457024` uses a local buffer where Neko-nin `0x40ce84` uses shared storage.
The CG wrapper `0x435684` supplies the extra flag before calling that
normalizer. Naming tables, all suffix/error paths and concurrent ownership
are not fully paired. Drapri also adds bitmap-byte `+0xb1` writes in the
cache job and allocator (`0x418652`, `0x4187a3`, `0x425b7c`). Direct
displacement readers found in codec objects have not been proved to alias
that bitmap field. This is not a claim that the byte has no reader.
Glyph measurement at `0x441fd8/0x4420cc` has matching normalized
instructions; GDI state, remaining layout callbacks, texture dispatch and
the complete drawing loop still require separate evidence.

**Observed and open (481 displays).** Maggot Baits `0x41c1d8` enumerates
display rectangles through callback `0x45b85c`, with a reported count capped
at 15. If enumeration is unavailable, it records primary-display metrics
at origin zero. Selection, display-mode changes and failure behavior of
the full chain are not established by this callback comparison.

**Observed (290, 481, 500 and 555).** `CG MID` copies the mask's blue channel
to the target alpha at command time. A hidden mask is valid. A missing
mask or one without a bitmap leaves the target alone. A size mismatch
is an error. Erewhon compares dimensions at `0x42a077` and writes the
alpha at `0x42a0ac`. Neko-nin uses `0x42017d–0x4201dc`. Eroge checks sizes
at `0x414537–0x414555` and writes the blue byte at `0x41457c`. euphoria
checks at `0x41d64f–0x41d669` and writes at `0x41d690`.

**Observed (247).** Four-leaf stores `MID/MNO` by name at
`0x412c35–0x412c88`. At draw time `ME=1` enables the binding. The
reader at `0x4046aa–0x404729` looks up the hidden or visible mask and
reads its BGR bytes as three inverse-alpha values. If the name is
unresolved it reads the source's own inverse-alpha plane. `ME=0` disables
both paths. The row at `0x4049c1–0x4049ff` uses the same clipped coordinates
as the sprite. A size mismatch reaches `0x404a57`. With TID active, the
inverse channels feed the masked row at `0x4048f5`.

**Observed and derived (software rows).** The normal, add and screen rows
depend on source alpha allocation, layer opacity and the packed-loop
boundary. In 481 and all three checked 555 programs, Normal with unmarked
input and A=128 uses the pair averaging path at `0x401538`. Their marked
Add scalar rows at `0x401340` and `0x4011e4` cap source alpha plus one
at 255. The 290 and 500 Add workers and the 500 Normal and Screen
rounding branches use different row kernels. Advanced table rows agree
across Eroge, Erewhon, euphoria, Neko-nin, Drapri and Sacrifice after
normalizing relocated addresses.

**Observed (247/290/481/500/555).** The unmarked Add row in the BGRA
builds scales source bytes before saturated addition in each two-pixel
block. The last pixel takes the saturated difference first, then scales
it (`0x4011b4` in all tested BGRA builds). Four-leaf's unmarked Add at
`0x406e90` uses the latter order for the entire BGR row. These branches
were checked with the executables' native CPU and table initialization.

At full opacity the unmarked BGRA Multiply row writes
`(dst * (src + 1)) >> 8` to all four bytes. The selected workers are
`0x402700` in 290, `0x40267c` in both checked 500 builds, and
`0x4029b4` in 481 and the three 555 builds. Four-leaf uses the BGR
lookup at `0x407944` and divides the product by 255.

**Observed (247).** The first packed Normal group reads MM3 at `0x40195d`.
The layer loop at `0x404ca8` advances directly to `0x4044a3`, retaining
that register across layers. A marked partial Normal row leaves its packed
alpha weights plus one in MM3 (`0x40164e–0x401651`); full Normal leaves
source products (`0x40195d–0x401966`). Other checked MODE and TID rows
preserve it. This is the fastest CPU tier (`0x402071`); the middle one
writes MM3 without reading it. The host carries those low bytes through the
scene's layer loop, including groups and intervening scalar modes. The loop
starts at the topmost layer that hides everything below it: visible, MODE 0,
A=256, no MID name, no alpha plane, no TID or T=256, and covering the
rectangle to draw (`0x4042bf–0x404400`). Painting a group as a TID mask
leaves the bytes alone, since the engine reads the group's bitmap. A group
is painted as a whole into that bitmap, also when part of it is outside.

**Open (247).** The initial frame value remains zero; earlier frame or
operating-system register contents are unknown. The engine draws only the
changed rectangle of each group (`0x40559c`), and packed pixels count from
its left edge. The host redraws everything. A changed group is painted before
its visibility, A, T and position are tested (`0x4044b9–0x4045ea`), so a
group nobody sees can leave its products too. The host skips such groups.

**Observed and derived (555 window).** Drapri keeps the window bitmap
between frames. A command marks a layer only when it changes it. The
setter compares each value before it stores it, for example the opacity
at `0x423d64–0x423d8d`. The mark covers the layer's whole bitmap
rectangle at its own and its parents' positions, visible or not and
ignoring its clip (`0x410550`). Each layer set on the way clips the mark
to its own size and drops one entirely outside (`0x41060c`,
`0x41063c–0x410712`). A set without a size passes the mark on unchanged.
A changed set marks its visible direct members that have an opacity
(`0x425e84`, `0x425f58`). The marks merge into one rectangle. A value
changed and changed back within a frame is still marked. The next frame redraws only that
rectangle from the topmost layer that hides it, or clears it first
(`0x404a51`, `0x4034b8`). Each row starts at the rectangle's left edge,
which decides the packed pairs, so the same layer can round differently
from one frame to the next.
The request for a full redraw at `0x40489e` applies only to Direct3D
presentation.

**Observed and derived (555 workers).** A layer's clipped rows are split
`floor(H*j/N)..floor(H*(j+1)/N)` between N drawing workers (`0x406224`).
N is min(cap, max(1, processors)) (`0x4688f0–0x46892c`). The cap is 4,
or 1 when `yscfg.dat` holds zero at offset 0x10 (`0x46667d`). The
processor count is the low byte of GetSystemInfo's count compared as a
signed byte, so a count whose low byte is 0 or at least 128 gives one
worker. The settings test compares the whole 32-bit value. The host uses
the same rule with the machine's processor count. `render` and `oracle`
take `YURIS_PROCESSORS` instead when it is set. Neko-nin
(`0x469fdc`, `0x466e29`) and Sacrifice (`0x469b40`, `0x466a3d`) use the
same rule and defaults. Each worker keeps its own MM3 across layers and
frames. The first packed marked Normal pixel of a slice reads it
(`0x402476`). Rows that write it leave the low words of blue and green:

| Row | Leaves |
| --- | --- |
| Marked Normal, A=256 | the products (`0x402388`) |
| Marked Normal, A<256 | the second result of the last pair (`0x40201c`) |
| Unmarked Normal, A<128 | the signed change of the second pixel of a pair (`0x4015fe`) |
| Unmarked Normal, 128<A<256 | the second result of a pair (`0x4016f4`) |
| Unmarked Screen, A=256 | the result (`0x413b58`) |
| Unmarked Linear Burn, A=256 | the source (`0x415850`) |
| Unmarked Linear Light, A=256 | twice the source (`0x4166fc`) |

Unmarked Normal at A=128 and A=256 and the other checked rows leave MM3
alone. The host keeps a window bitmap for 555, marks a layer whose drawn
state differs at the end of a frame or between two visits within it, and
gives each of its workers an MM3. Only the main window keeps the bitmap,
and only while it shows the whole scene at the window's size. Other
windows draw whole frames without the workers' registers. The host's
marks differ from the original's in these ways:

- A changed layer set marks all its members, including hidden ones and
  the members of nested sets. The original marks only visible direct
  members with an opacity, and a nested set keeps its own rectangle.
- Deleting a set marks the places of its members too. The original marks
  only the set's own bitmap (`0x43ad20`).
- A layer without a bitmap marks nothing. The original's rectangle for a
  zero-size bitmap is not modeled.

A redraw draws the members of a set into the set's buffer and then into
the window, where the original draws them straight into the window. The
order of the first frame and of visibility changes is not modeled. Save
thumbnails and copies of the main window are drawn again from the scene,
not taken from the kept bitmap, so they can differ by a few levels.

**Open (290/481/555).** The masked rows (`0x40331c`), jobs 21, 29 and 41
and the decoder jobs 1001–1003 also run on the workers. Their MM3 effects are not modeled. The texture
backend draws whole frames.
481 and 290 draw from a cleared frame with a zero initial value. The
checked 500 Normal row does not consume prior MM3. The same holds for the
MM1 pair of TID rows. 290 splits a layer's rows between its threads
(`0x41a84b–0x41a92c`), by default two at most and no more than the CPU
count (`0x447889–0x4478c0`). The host draws 290 in one task.

**Observed and derived (Neko-nin Steam title).** Three preserved capture
differences occur at the first packed pixel of a possible drawing slice:
(1062,369), local row 5 of a 107x21 button at (1061,364); (1082,476),
row 0 of a 73x20 button at (1082,476); (1088,540), row 12 of a 51x24
button at (1088,528). The slice builder at `0x4061cc` uses
`floor(H*j/N)..floor(H*(j+1)/N)` (`0x40621b`, `0x40622e`). Each slice's
first packed iteration reads MM3 at `0x402476`. Multiple thread counts
put boundaries on those rows: in the positive signed-byte mathematical
domain, 4, 8, 12, 15, 16 and 18–127 fit all three. This does not establish
the supported pool capacity, selected count or register contents. Those
runtime values were not collected. The host's slices follow the
processor count as described above. These three pixels have not been
checked again.

**Observed and derived (bitmap merge).** 481 and 555 `MERGE/MERGE2`
choose separate RGBA kernels. MERGE2 multiplies the stored destination
alpha inside the overlap by its layer opacity and keeps the layer opacity.
The source and destination pixels use their stored fourth bytes. Four-leaf
uses BGR MODE rows on an unmarked destination and its inverse-alpha merge
row on a marked one. The 247 command table has MERGE only.

**Observed and derived (290, 481, 500 and 555).** Scripts advance regular
fades with `CG A` and masked fades with `CG T`, often in a task that
yields at `WAIT FRAME=1`. The renderer reads the current properties
during each presentation. Erewhon stores `TID` and `TIDNO` at
`0x42a0ed–0x42a19d`, checks the zero endpoint at `0x408d42`,
and looks up the current mask again at `0x408f23`. A bound mask with
`T=0` hides the layer. The default `T=256` uses ordinary opacity.
In between, a missing mask uses ordinary opacity. A present mask must
match the source dimensions. The mask can be hidden. A layer set with a stored
bitmap can supply those pixels. Erewhon draws a child's group buffer at
`0x408d06–0x408d1c` before testing the group's visibility. The group entry
at `0x408b31` clears its alpha flag for the recursive call. TID gets the
group's bitmap pointer at `0x408f84–0x408f91`. The host builds the RGB
surface for a referenced layer set from its children and dimensions.
An unresolved name falls through to ordinary opacity (`0x40972f`).

**Observed and derived (481 and 555).** For mask blue channel `b`,
Erewhon's lookup at `0x409128–0x409190` uses
`clamp(((b * TA) >> 1) + (TA >> 1) * T - 128 * TA + T + 1, 0, 256)`.
At `TA=256` the table is a hard cutoff at `b >= 256 - T`
(`0x4092a9`). The table is multiplied by `A` and shifted right by 8.
**Observed (290).** The complete TID task at `0x44161c` advances physical
DIB rows (`0x441754–0x441768`), so packed MM1 history travels from the
lowest visible row of a task upward. It does not restart at each row. Erewhon's
complete task at `0x425bb4` advances its top-down rows instead. Both task
paths were compared with clipped horizontal origins and multirow images.
The same table is built at `0x41a72f–0x41a7ab` in 290 and
`0x42318f–0x4231b5` in 500, and at `0x406497` in 555.
481 stores `TA` as a 16-bit integer without a range check
(`0x42a811–0x42a83d`) and only compares `TEX` with 1
(`0x42a8a4–0x42a8b3`), so other values do not stop the script.
The scalar normal path skips weights at most 1. It interpolates
RGB at `0x41d3a8` and multiplies by source alpha before the
16-bit shift at `0x41d44c`. Neko-nin uses `0x40641c` and
`0x4137f0`. These rows do not read the destination alpha, and the scalar
ones keep it. In a layer set or a copied set the host uses the shared
software compositor instead.

**Observed and derived (247).** Four-leaf keeps 24-bit rows and a separate
alpha plane. `0x42c923–0x42ca95` fills the row routines by `MODE` and
`A>>8`. For a Normal layer without an alpha plane, each byte of the mask
weights the byte at the same place in the row. With
`base = (TA>>1)*T + T - 128*TA` the routine at `A=256` (`0x406b14`, whose
pointer `0x491e60` holds the MMX loop `0x401cac` on an SSE processor) uses
`w = clamp(m*(TA/2) + base, 0, 255) + 1` and writes
`d + ((s*w)>>8) - ((d*w)>>8)`. It takes four bytes at a time. Two copies of
`base` share one register pair (`0x401d06–0x401d1c`), so a negative base is
one lower for the second and fourth byte. The bytes left over at the end of
the row use `w = ((m*TA)>>1) + base`, skip `w <= 1` and write
`d - (((d-s)*min(w,256))>>8)`. For `A<256`, `0x406b38` takes one weight per
pixel from the blue byte and looks `(d-s)*A/256`, rounded toward zero, up in
the table built at `0x4302cb–0x43032f`. The Normal source-alpha rows at
`0x406c98` and `0x406d68` fold the inverse alpha plane into the mask weight.
The MODE 4 and 7–18 rows apply inverse source alpha first, TID weight second
and layer opacity last. Difference truncates the last signed divide toward
zero (table builder `0x4302db–0x4302ec`). The marked TID rows use the blue
inverse-alpha byte for all three colors, also when MID supplies the plane.
Multiply reads that byte at `0x407cf8` and `0x407dfc` for its two opacity
branches. The compositor writes 24-bit RGB.
It does not write the destination's separate alpha plane.

**Observed (290, 481, 500 and 555).** `CG FILE="" SX=... SY=...` also
creates the sized opaque bitmap in these builds. Erewhon allocates
it at `0x42a701–0x42a775` and fills it at `0x42b103`. euphoria 1.02 uses
`0x41da31–0x41da89` and `0x41e520`. Drapri uses
`0x424d26–0x424d80` and `0x424de3`. Script transitions preallocate
their destination this way and then clear its alpha before use. Eroge
290 follows the same rule at `0x41482b–0x414883` with the fill at
`0x414b9e`. In Erewhon `0x42a6eb–0x42a733` treat only the value -1 as an
absent size, and `0x42a74b` refuses a width above 8192. A zero width or
height passes both tests and allocates a bitmap without pixels. With a
named file the two sizes crop or pad the decoded image. The native copy at
`0x42b0c9–0x42b22b` clears the destination to opaque black, then copies the
overlapping RGBA bytes. An empty name loads its 1x1 bitmap first and goes
through the same copy, so texel (0, 0) keeps that pixel. A single size produces
the fatal diagnostic `0x18793` at `0x42b290`. Four-leaf, Eroge,
euphoria and Drapri pass the same fatal flag. `MID` is found by name in group slot 0. Only
CGACT reads `MNO` (Drapri `0x423af3–0x423b3c`, `0x4276ac`).

**Observed (290, 481, 500 and 555).** A search that finds no file returns 1,
with or without an extension in the name. The loader then creates the same
bitmap as an empty name and the command goes on. Four-leaf stops the
script when lookup fails. Its loader reports `0x18704` at `0x413ea7`.
The reporter stores the fatal flag at `0x432acb`. The interpreter checks
that flag at `0x4027cf` after the command returns.
The 481 paths are `0x40c994`, `0x40cbd8` and `0x40c5e0`. The 555 paths are
`0x43f5fc`, `0x43f848` and `0x425b74`. Eroge uses `0x415788` and euphoria
uses `0x41ee57` for the empty bitmap. The file-load workers replace RGB
in zero-alpha pixels with 128. The empty bitmap's alpha flag is clear.
The software painter keeps this flag separately from the fourth byte.

**Observed (247/290/481/500/555).** `CGACT` selects operations by native
presence order, including supplied zeroes. The text VM and renderer share
that selection. `SIZE*` precedes the pixel effects; `MERGE*` precedes
`TRANSITION*`, then `XOR/AND/TRIM/RESIZE`, `COPY*`, `SWAP*` and texture copies.
`TEXT` draws and continues to the later operations in all five versions.
The modern `BNO` immediately before `TEXT` also continues. An earlier
terminal skips both. A later terminal retains the selected bank; the
modern default exit resets it to zero. A successful `FONT` also resets
the bank. The handler ranges are `0x417b50–0x418db8` (247),
`0x41bd4c–0x41dda4` (290), `0x42bccc–0x42ed98` (481),
`0x4240d8–0x42666c` (500) and `0x426088–0x42913c` (555).
The native-derived test matrix covers all 3,383 legal selector pairs.

**Observed (247/290/481/500/555).** `CGACT` checks every argument, then looks
up `ID`. Without that image it returns success and nothing else happens: no
bank change, no operation and no diagnostic. With it, the other names are
resolved before the operation is selected, for every operation. A missing
image is created as 1x1. 481, 500 and 555 resolve each name up to the last
one given, so `ID3` alone also creates the image with the empty name. 247
and 290 resolve the given names, and a number is enough for them. A name
that ends with a slash is a diagnostic. `COPY`, `COPY2`, `SWAP` and `SWAP2`
report a missing `ID2`. `TEXT` without `SETSTR` returns -1 after the bank
was set: the bank stays selected, the later operations do not run and
nothing is reported. The host does the same in both modes and only notes
the skipped text. 247 opens the alpha plane of `ID` first
(`0x418998–0x418a1c`). The 555 addresses are `0x426199` for `ID`, `0x4290d9`,
`0x42907f` and `0x429027` for the other names, and `0x427d35` for `TEXT`.

**Observed and derived (481).** The `CGACT` dispatch checks argument
slots 36 and 37 at `0x42db58` and `0x42dbcc`. The native
argument decoder accepts 0 and 1, and either supplied value selects
the operation. `TRANSITION` uses
`ID` and `ID2` as sources and writes into `ID3`. The call
`0x42dbac → 0x43b36c` uses `min(255, SET)+1` as the second source
weight out of 256. The host accepts `SET=-1` for a zero weight. The row routine
interpolates the four bytes with a signed shift. Its midpoint is the
exception described below. `TRANSITION2` uses `ID3` as a blue
mask and writes into `ID4` (`0x42dc30 → 0x43b53c`). It uses
`256-min(255, SET)` for the reverse progress and `SET2` for the
lookup precision. The two endpoints copy a source. In between,
`0x43b8c6–0x43b983` writes `b - (((b-a)*w) >> 8)`, including alpha.
`X/Y` set the destination origin. The following dispatch slot at
`0x42dc50` is `XOR`. The command tables of 290 and 500 have `TRANSITION`
alone, and that of 555 has both. **Observed (555).** `TRANSITION2` returns
success without drawing in all three checked builds: Drapri and Sacrifice
`0x427f5f–0x427f7e`, Neko-nin `0x4278e3–0x427902`. The command resolves
`ID` and the supplied sources through `ID4` (Drapri `0x4261fa–0x426541`).
The branch rejects zero sources at `0x427f6a → 0x428bb4`. With any of them
it returns without a pixel call or a bitmap check. The host keeps the destination unchanged for 555; ordinary `TRANSITION`
still draws. The 481 masked row and its lookup builder were checked at
Erewhon `0x43b898/0x43b9a4`, Maggot Baits `0x43b5f8/0x43b704`, and
Fraternité HD `0x43b898/0x43b9a4`, including signed precision extremes.

**Observed (290, 481, 500 and 555).** The start-up code fills a pointer
with one of several row routines, by CPU tier. In 481 the pointer is
`0x5d34a0`. Tier 1 stores `0x402fe0` at `0x40362a`. Tiers 2 and 3 store
`0x402d7c` at `0x403737` and `0x403844`. `0x43b4de` calls it once per
row with four bytes per pixel. The routine takes eight bytes at a time,
and the remaining bytes go through the byte loop at `0x402fae`. Below
and above weight 128 the eight-byte loops multiply with `PMULHW`.
**Derived.** Those two loops equal the byte loop for every input.
**Observed.** At weight 128 (`SET=127`) the tier 2 and 3 routine
averages with `PAVGB`, which rounds up: `0x402c49` in 290, `0x402efd`
in 481 and 555, and `0x402ba5` in 500. The byte loop rounds down, so an
odd last pixel differs from the others. Tier 1 adds two halved values
at `0x40317a`. The host follows tiers 2 and 3. The 247 command
table has no `TRANSITION` operand.

**Observed and derived (481 and 555).** For plain `TRANSITION`, the
native routine clips the first source rectangle against the existing
destination. It then reads each source row using that bitmap's own
stride. 481 uses `0x43b36c`. Drapri 555 dispatches at
`0x427ef1–0x427f3f` to `0x439ab8`. The clip helper at `0x406560` is
called at `0x439b48`, and the row offsets are computed separately at
`0x439c00–0x439c2a`. This accepts Drapri's `yst00172:0x338`, where
the first source is 2075×2923 and the second source and destination
are 2076×2923. The last destination column stays outside the operation. **Observed (481).** `TRANSITION2` finds its rows the same
way for both sources and the mask, at `0x43b736–0x43b77a`. At `SET=0` it
copies only the first source (`0x43b7ea`) and at `SET=255` only the
second (`0x43b627`). Neither handler compares the second source or the
mask with the rectangle. A narrower bitmap therefore continues into its
next row. **Unknown.** Past its last pixel the original reads whatever
memory follows. The host leaves those destination pixels alone and
reports a stub. REA evidence for
555 is `ev_ccdd1e6a979138b602b932207cebbb937d1d30b3ed9d5a8f8ff6c293bce94cf8`
and `ev_31065c957d2a6389418fc66f706711132aacfdb247d30decba21dbb2240b0c8d`.

**Observed and derived (481 and 555).** Two embedded D3D9 pixel shaders
handle textured layers. In Erewhon `TEX=1` marks such a layer at
`0x42b2cc–0x42b303`. The D3D draw reads `TID` and `FID` at
`0x4140bb–0x414188`, and `CG F` writes crossfade progress at
`0x42ae61`. The mask shader reads its red sample and scales source
alpha by `A/256 × saturate(T × (TA+2)/512 − TA × red/2)` for
normalized red. A resolved mask with `TA>0` takes priority at both
endpoints. An unresolved texture reference leaves the ordinary draw
available. The other shader mixes both RGBA samples with `F/256`
and modulates the result alpha. The parameter writes are at
`0x416f52–0x417029` and `0x416e10–0x416e8e`. The host evaluates
these equations on the CPU for explicit textured layers with aligned
bitmaps. It reports the software backend to scripts.

**Observed (481, 500 and 555).** The 481 and 555 `TEX` upload and `DXDRAW`
handlers test the device mode (Erewhon `0x42b2cc` and `0x42aee9`,
Drapri `0x424f97` and `0x424b40`). `DXBUF` still binds the target at
`0x42a8b9` and `0x4244ac`. The two texture-copy commands need a device.
Drapri `TEXSSCOPY` has a null-device exit at `0x43a765`. Its
`TEXCOPY` reaches the uploader at `0x43a6c4` and its scripts guard the
call. The host leaves the CPU bitmaps and uploaded pixels alone for both
copies in software mode.

## Bitmap effects and texture readback

**Observed and derived.** In the ordinary `CGACT` rectangle, both endpoints
are inclusive. Erewhon clamps each signed 32-bit endpoint to the source
independently (`0x42c2f1–0x42c56c`). `SIZE` and its filter variants use
their own maps. 247 moves each of their endpoints into the bitmap first. `RESIZE` reads signed margins. `MERGE` and the bitmap fades
use placement offsets. `TEXT` reads its pen position again before drawing.
`ROTATION` and `MOSAIC` reject explicit crop endpoints. An absent `CGACT`
source returns success in Four-leaf (`0x417c3a–0x417c49`), Erewhon
(`0x42bddf–0x42bdf1`) and Drapri (`0x42619b–0x4261ad`). Erewhon's
`RESIZE` at `0x43c399` rejects a zero or negative output extent.
Its padding is RGBA `[128, 128, 128, 0]`. Eroge
(`0x4283de–0x4283f6`) and euphoria (`0x430406–0x430422`) use the
same padding and copy the source's alpha flag to the destination.
Adjacent reversed endpoints give a zero extent for COPY2 and REVERSE.
A single negative extent can send REVERSE to the fatal allocation branch
(`0x42d728`, `0x430e06–0x430e6f`). Two negative extents can end up with
an allocated native bitmap header and no pixel writes. The host rejects
negative bitmap dimensions and keeps the prior destination.

**Observed and derived.** The 290, 481, 500 and 555 workers read alpha at the beginning
of the source row for cropped SAIDO and AKARUSA. This includes both euphoria
builds and the Neko-nin, Drapri and Sacrifice builds; euphoria 1.02's SAIDO loads
the row-origin alpha at `0x429be1–0x429bed`. MEIDO reads alpha at the
RGB crop's X. The 481 and 555 BLUR6 worker starts its running average with
the available pixels, including source-row taps outside a short crop. The
host bounds its reads and writes to the backing images.

**Observed and derived.** Four-leaf RECTPAINT uses mode 11 of `0x4190cd`.
It allocates a cropped DIB and calls `0x41bc84` for RGB. If the source has
an inverse-alpha plane, `0x41973e–0x41979c` repeats SET's high byte across
that plane's three channels. Its visible alpha is therefore `255 - SET.A`.
An unmarked source stays unmarked and opaque. The wrapper writes the crop's
width and height to the bitmap at `0x4194ea–0x4194ed`.

**Observed and derived.** Four-leaf MERGE into an unmarked DIB advances
physical rows from the bottom upward (`0x41f94a–0x41f9d7`). The display loop
walks the same row table the same way (`0x404997–0x404a42`), and so does the
290 display task (`0x4414f8`). A marked source at full layer opacity retains
the packed products between those row calls. The 290 pixel pairs also align to
the address of the physical row. The other engines draw from the top row.

**Observed.** The 290 and both 500 AA glyph workers write pixel pairs for
odd character widths. A second pixel past the right edge aliases the first
pixel of the adjacent physical row, while remaining inside the allocation.
This reaches the preceding logical row in 290's bottom-up DIB and the next
logical row in 500's top-down BGRA buffer. euphoria advances each pair by
eight bytes at `0x405d14` and `0x405f40`. A rotated glyph that is not square
reaches past the row in 481 and 555 as well. The host preserves these in-buffer
writes and discards addresses beyond the backing image.

**Observed.** Four-leaf's paired glyph writes instead cross a bottom-up
24-bit DIB with four-byte row alignment (`0x4035c3–0x4035c7`,
`0x4037f1–0x4037f4`). Its zero to three padding bytes can consume part of
the extra BGR pixel. Remaining bytes change the first channels of the
preceding logical row. The separate inverse-alpha plane has the same
layout; visible alpha comes from its B byte.

| Operation | Observed inputs and derived sampling |
|---|---|
| `SIZE` | Erewhon dispatches both ordinary and F operands to mode `0x0a` at `0x42ca34`. The wrapper divides each F operand by 100 toward zero. `0x418290` advances a 16.16 map over the inclusive span. Four-leaf `0x41cb58` and Eroge `0x424a20` traverse the rows from the bottom. |
| `SIZE2` | Four-leaf `0x41c8fc` uses the endpoint difference over the output length in an 8-bit fractional map. Eroge adds one to the span. With SSE it uses `0x42468c` and the row worker `0x441bd8`, which rounds each row product down to its high word, as the later workers do. Without SSE it uses `0x4240a4`. The later fixed paths use the rules above. The host tracks the native alpha flag in addition to the resampled alpha bytes. |
| `SIZE3/4/5` | Four-leaf `SIZE3` uses integer box reduction at `0x41c584`. Later `SIZE3` uses cubic weights. `SIZE4` uses version-specific supersampling. `SIZE4=1` averages a 2×2 grid in 481 (Erewhon `0x426583`). 555 averages only the two samples of the upper row, because the lower row is written past the buffer that the average reads (Drapri and Sacrifice `0x42024a`, Neko-nin `0x41c8b2`). A box filter that would enlarge divides by zero in the engine. The host reports it and keeps the bitmap. 481 `SIZE5` uses separable Lanczos2 with discarded outer taps, while Drapri `0x4346f8` reflects the edge taps. euphoria 1.02 uses a separate five-tap-by-five-tap sinc filter at `0x42a7a8`. Eroge mode `0x33` does not write its interior. |
| `ROTATION` | A signed SET remainder modulo 360 reaches the image kernel. The target keeps its source size. The Neko-nin transfer is at `0x43507b–0x435089`. Rotation mode 2 has untouched spans. Fresh software buffers start those spans at zero, which is alpha 255 for the inverse plane of a marked 247 image. 247 has no `ROTATION2`. |
| `SAIDO`, `MEIDO`, `AKARUSA` | Erewhon `0x436494` adjusts each channel's distance from the RGB mean, using a common gain when a channel would clip. `0x435704` uses three headroom curves. `0x431378` adds `SET−128` with saturation. |
| `MOSAIC`, `BLUR6` | The mosaic grid is centered on the bitmap. It averages each RGB cell and keeps each pixel's own alpha. Four-leaf and Eroge build the grid from bottom-up rows. Erewhon `0x434434` runs two clipped blur passes. It filters the alpha plane and clears RGB when the bitmap has alpha. Otherwise it filters RGB. |
| `GRADATION` | Neko-nin `0x42df7c` writes an alpha slope across whole rows from the two signed SET endpoints. The Y endpoints choose the rows. With a named ID2, the worker marks both alpha flags and writes linear source rows. The result has the crop dimensions and retains the corresponding prefix of that buffer. |

**Observed.** Erewhon's rotation clears the prefix, draws the span, and clears
the suffix at the running write pointer (`0x43a221`, `0x43a2d8`). For an empty
span with crossed edges, clearing can extend into the following row. The
software renderer limits the clears to the owned raster. Mode 2 (`0x439a49`)
uses linear addressing and can read the extra row of the source allocation.
The 290, 500 and 555 workers clear and read the same way, and the 247 DIB
workers clear across rows too. The rows of all ten tested builds match.
Four-leaf calls its rotation workers on the inverse-alpha DIB too
(`0x41d081`, `0x41d0b6`). The workers clear its bytes to zero, producing
opaque alpha in the cleared spans. The alpha byte used for a pixel is the
first of the three DIB bytes.
Four-leaf's mode 2 quarter turns validate X and Y before sampling
(`0x41e01b–0x41e037`, `0x41e1f4–0x41e210`).
With an equal-area named destination, the worker writes using the source
pitch while the destination retains its original pitch. Its identity path
copies only the pixel bytes of each row (`0x41ddf8–0x41de18`). The host
keeps both DIB planes in their byte layout for the duration of rotation.

**Observed.** Four-leaf runs the `SIZE2` and `SIZE3` filters on the inverse-alpha bytes stored in its DIB plane. It calls the same SIZE3 kernels for RGB and inverse alpha (`0x41c38f`, `0x41c3dd`). The host applies the interpolation or reduction to the inverted byte before converting it back to visible alpha. An unmarked Four-leaf `SIZE` produces opaque pixels.

**Observed (247/290/481/500/555).** The resize commands share one byte
selector. For `SIZE2` the selector is `0x14 + value`. Four-leaf
`0x41c738` interpolates horizontally for selector 0x16. Its 0x20 worker at
`0x41c450` averages two diagonal samples. The other builds let an
unassigned worker go through the size and storage update with no interior
writes. Eroge 0x33 clears the margins and keeps the reused interior.
For a new buffer the host initializes the unwritten bytes to zero. In 247
that makes the unwritten pixels of a marked image opaque.

**Observed (247).** Four-leaf `0x41bf9d–0x41bfc6` reuses a named DIB
only when both dimensions agree. It clears the target alpha plane when
the source lacks one (`0x41c41c`). When the source has a plane and the reused
target lacks it (`0x41c247`), RGB is written before the worker exits. The
target retains its absent alpha plane. An unnamed resize uses new storage.
The Four-leaf CGACT command table contains RECTPAINT only. Its handler at
`0x4188f9–0x418974` sends mode `0x0b` to the BGR worker. The next slot
dispatches TEXT, which can allocate an inverse-alpha plane separately.

**Observed (481 and 555).** Erewhon's CGACT skips the ROTATION2 field at
`0x42cdaf–0x42cdbe`. The Neko-nin 555 dispatcher enters `0x437218` and uses
the bilinear worker at `0x43751c`. The rotated neighbor positions use the
absolute fixed sine and cosine steps. Named rotation destinations can
reuse equal-area storage. Unwritten mode-2 spans retain that storage.

**Observed and derived (default 500).** The selected CGACT table has
ROTATION but no ROTATION2 field. The two ordinary rotation routines at
`0x42e37c` and `0x42d538` in 1.02 (disc `0x42e280` and `0x42d43c`) prepare
their angle, 16.16 steps and corners on the main thread at PC24. All 360
integer-degree step pairs matched hardware x87 on both executables.
For the seeded 800-input matrix, both executables matched all 637 bounded
nearest cases and all 800 linear cases byte for byte. The remaining 163
nearest cases reach a clear past the logical bitmap. Tests check only
the host's own no-panic and size invariants for that group. They do not
give those inputs a native hash. The generic bilinear host API retains
its previous model; no 500 script dispatch to it is claimed.
The separate narrow nearest-rotation group for 500 also checks only
the host's allocation invariants.

**Observed (500).** SIZE2's PC-sensitive-looking instructions at
`0x40c062–0x40c10b` construct sharpening tables, not coordinate grids.
Both complete 256-entry tables are identical at PC24 and PC53. The
513-entry cubic table is also identical. For SIZE5, all 1,280 one-axis
phase weights from `0x42aebc` and `0x424194` in 1.02 (disc `0x42adc0` and
`0x424098`) have identical integer results at both precisions. Hardware
SIN with the native binary64 return boundary confirmed those weights.
The existing integer kernels therefore remain unchanged. Image workers
retain 53 bits; no PC24 or FMA operation was added to their pixel loops.

**Observed and derived.** `CG REMALLOC` is a 0–1 state in 481, 500 and 555.
The native resize branch can retain the destination backing when both
dimensions shrink. Erewhon compares dimensions at `0x437481–0x4374ab`.
Drapri compares its backing limits at `0x434694–0x4346c9` and then sets them
to the new size (`0x434358–0x434372`), so they always match the bitmap. 290,
481 and 500 copy the alpha flag only with a new buffer (Eroge `0x42192a`,
Erewhon `0x4373e6`, euphoria 1.02 `0x42a6e7`). A resize into a target of the same
size, or into the kept buffer, leaves the target's flag alone. 555 always
copies it (Drapri `0x4342e7`).

**Observed and derived.** Drapri `TEX=1` uploads a snapshot of the CPU bitmap
and sets the pivot from half its dimensions (`0x424f97`, `0x407911`). A later
`FILE` or pixel edit leaves the uploaded pixels available until the next
upload. `TEXCOPY` refreshes an existing ID2 texture without editing its CPU
bitmap (`0x43a6c4`). `TEXSSCOPY` draws one texture into a canvas-sized target
and reads back the four channels (`0x43aa6a`, `0x43aad3`). Both
Erewhon (`0x43c928`) and Drapri (`0x43aa7a`) use the main window
dimensions for this operation and pass no TID or FID texture.
The command resolves or creates its named destination before the worker
runs (Erewhon `0x42c0ce–0x42c0dc`, Drapri `0x426466–0x426471`
and `0x4290d9–0x429105`). `DXBUF` binds a
single target at `0x4244ac`. `DXDRAW` at `0x424b35` reads the texture scene
back into that target when its dimensions match the canvas. The distinct
500 entry `0x41daea` captures a selected layer. Its device worker at
`0x423f20` clears the render target to opaque black. A selected layer with
no texture skips the sprite worker at `0x40834a` and still takes the
canvas-sized readback at `0x42403e`. The temporary surface at
`0x40c6a7` is created in system memory. Passing this surface to
SetRenderTarget leaves the main render target selected, which is the source
of GetRenderTargetData at `0x40a5cb`.

**Observed and derived.** Integer X and Y update the fixed position on change.
FX and FY take priority and also update the integer positions by dividing
by 100 toward zero (`0x423e28–0x423fbd`). The texture scales FBX and FBY use
ten-thousandths. The rotation angles and pivot use hundredths. The 555
rotation helper applies FRZ around Z, FRY around X and FRX around Y. The
usual texture path uses clamped bilinear sampling and limits each tile to
512 × 256. The CG handler passes those limits independently of TSX/TSY. The
script's MIPMAP value is stored temporarily and the default engine setting
allocates one level on 481 and 555. The 500 allocator at `0x407282` would
request four levels, but its only upload caller is TEXCOPY and skips initial
allocation. FSD, FMD and FQU default to 128, `0x808080` and 0. Ordinary
sprites do not read them. The 481 kind-2 sprite path passes
`(FMD << 8) | 255` to ordinal `0xe2` of YSEmote.dll, obtained at
`0x4687ff` and called at `0x4141d1`. The sample has no separate copy of
that module, so the effect inside the library remains open.

**Observed and derived (default 500, unrotated texture readback).** The
main thread divides signed FILD coordinates by 100, subtracts the half-pixel,
and prepares each tile edge as `(span * (scale / 100)) / 100` followed by
an edge addition. Each arithmetic instruction uses PC24. The XY vertex
stores are binary32; these bounded PC24 intermediates store exactly.
The full first-quad path `0x40832c–0x4086cc` and vertex helper `0x40a4a4`
matched 4,101 synthetic inputs on both 500 builds. For example, FY=-33
gives -0.8300000429153442 after the half-pixel correction. The native 500
UVs lack the later quarter-texel correction. The host prepares these
vertices before its pixel loop and leaves GPU interpolation at its
existing precision. Tile advancement at `0x408a35` also matched signed
scales and a 3×3 tile layout. Parent-call chains and the complete
rotated/D3DX matrix chain remain Open;
the existing nonzero-rotation model is retained.

**Observed and derived.** The CPU rasterizer follows the fixed-function
blend states for modes 0, 1, 2, 3, 5, 6, 7 and 9. euphoria's subtract state
(`0x409ae5–0x409b18`) uses ONE and INVSRCCOLOR, while Drapri's
(`0x40eaf1–0x40eb24`) uses SRCALPHA and ONE. The mask and second texture
reuse each sprite tile's normalized UVs and sample the bound tile at its
own physical dimensions. A missing secondary tile samples black with
alpha 1. Other MODE values use the current device blend and texture
stages (Drapri `0x40d8e7–0x40d942`, default ONE/ZERO/ADD).
The sprite gives them black diffuse RGB at full alpha, except 98 and 100
use the stored layer opacity in all four diffuse components
(`0x40d06a–0x40d07f`). TEXSSCOPY shares this state with the scene.

**Open.** GPU triangle edges, sampler precision and framebuffer rounding
still need a hardware reference. The ordinary host keeps software mode.

## Stubs and open checks

| Area | Current behavior |
|---|---|
| Textures and transforms | The CPU implements snapshots and readback as described above. `MFILE` and unhandled texture operands retain diagnostics. |
| Image effects | Unidentified resize variants, invalid output dimensions, unsupported masks and missing explicit files retain diagnostics. An existing image that fails decoding stops the render at the caller. |
| Font effects | Outlines, shadows, `BNO`, gradients, rotation and antialiasing follow the rules above on Windows. E-ris scripts parse ruby and supply its geometry. A 555 engine that the host cannot identify gets the nine-point outline, and the guess is logged. Off Windows, the fontdue path supports at most a vertical gradient, without outlines or rotation. It still needs accessible font files in the Windows font directories; ordinary CLI rendering fails at the first text draw when those files are absent. |
| Window and input | Headless capture uses the main logical canvas and the VM's scripted replay input. `WINDOW` uses `NO`, `CGID`, `SX` and `SY` for window 0. Other operands and other windows are logged. |
| Built-in text window | 247/290/481/500 support the native stream, controls, WAIT, binding and glyph consumer. All sample OUTPUTMODE sites select script output. The native startup mode is 1 but has no bound bitmap. Legacy NO binding retains a diagnostic. 555 has no old built-in window. |

The manual covers [CG](https://yu-ris.net/manual/yu-ris/html/cg/cg.html), [CGACT](https://yu-ris.net/manual/yu-ris/html/cg/cgact.html), [CGINFO](https://yu-ris.net/manual/yu-ris/html/cg/cginfo.html), [FONT](https://yu-ris.net/manual/yu-ris/html/font/font.html) and [WINDOW](https://yu-ris.net/manual/yu-ris/html/window/window.html).

## Dependencies

`yuris-host` owns image decoding, composition and font rasterization. It calls Windows GDI to resolve a missing installed face. `yuris-desktop` uses the existing `windows-sys` dependency for Win32 windows, GDI presentation and input. `yuris-core` uses the standard library. Licenses come from the package manifests.

| Package | Version | License | Use |
|---|---|---|---|
| `image` | 0.25.10 | MIT OR Apache-2.0 | Pixel buffers, resizing, image decoding and PNG output |
| `fontdue` | 0.9.5 | MIT OR Apache-2.0 OR Zlib | Software glyph rasterization |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 | Installed face and TrueType collection metadata |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | Windows GDI, DPI, window messages, input and system clock |
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | zlib checksum |
| `autocfg` | 1.5.1 | Apache-2.0 OR MIT | Compiler feature detection for numeric traits |
| `bitflags` | 2.13.2 | MIT OR Apache-2.0 | PNG decoder flags |
| `bytemuck` | 1.25.2 | Zlib OR Apache-2.0 OR MIT | Typed pixel and color buffer casts |
| `byteorder-lite` | 0.1.0 | Unlicense OR MIT | Image header byte order |
| `color_quant` | 1.1.0 | MIT | Indexed GIF color quantization |
| `core_maths` | 0.1.1 | MIT | Font parser floating-point helpers |
| `crc32fast` | 1.5.6 | MIT OR Apache-2.0 | PNG CRC checking and output |
| `fdeflate` | 0.3.7 | MIT OR Apache-2.0 | PNG DEFLATE |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | PNG zlib stream support |
| `gif` | 0.14.2 | MIT OR Apache-2.0 | Indexed GIF codec |
| `image-webp` | 0.2.4 | MIT OR Apache-2.0 | WebP codec |
| `libm` | 0.2.16 | MIT | Portable math for rasterization and color conversion |
| `miniz_oxide` | 0.8.9, 0.9.1 | MIT OR Zlib OR Apache-2.0 | PNG and flate2 DEFLATE backend |
| `moxcms` | 0.8.1 | BSD-3-Clause OR Apache-2.0 | Image crate color management |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | Generic pixel arithmetic |
| `png` | 0.18.1 | MIT OR Apache-2.0 | PNG codec |
| `pxfm` | 0.1.30 | BSD-3-Clause OR Apache-2.0 | Color conversion math |
| `quick-error` | 2.0.1 | MIT OR Apache-2.0 | WebP codec error types |
| `simd-adler32` | 0.3.10 | MIT | Fast Adler-32 checksum |
| `weezl` | 0.1.12 | MIT OR Apache-2.0 | GIF LZW coding |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | Windows linking |
| `zlib-rs` | 0.6.9 | Zlib | Optional flate2 backend retained in the lockfile |
| `zune-core` | 0.5.3 | MIT OR Apache-2.0 OR Zlib | JPEG test feature dependencies |
| `zune-jpeg` | 0.5.15 | MIT OR Apache-2.0 OR Zlib | JPEG test feature dependency |
