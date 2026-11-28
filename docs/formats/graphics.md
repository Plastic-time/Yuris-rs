# Graphics and headless frames

`yuris render` runs the script from `SYSTEM_START` and writes a PNG at the title menu or a dialogue checkpoint. The output dimensions come from YSCF and main-window `WINDOW SX/SY` commands. For `line:N`, the host follows New Game when no replay sequence is supplied. A supplied `--choices` sequence starts with the title choice. Four-leaf needs `--choices 1,1` to pass its opening choice.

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

## Layers and composition

| Evidence | Behavior |
|---|---|
| **Observed**, manual and scripts in 247/290/481/500/555 | `CG FILE` creates or replaces the bitmap. Replacement retains layer attributes. An empty `FILE` creates a 1×1 black pixel. `X/Y` put the bitmap's top-left at the stated position relative to its layer set. `Z` sets priority, `E` controls visibility and `A` is opacity in 0–256. Relative `X/Y/A` also appear in script operands. |
| **Observed**, manual, 247/290/481/500/555 | IDs ending with `/` form layer sets. `SX/SY` on a set clip its children in the set's coordinates. The set's opacity applies to its composited pixels. `:/W0/` addresses the main canvas. `WINDOW CGID` can select another root. |
| **Derived**, 247/290 and 555 | An existing numbered layer can be referenced as `name.n` in older scripts. Four-leaf loads `CG` with `NO=1` and fades `CG.1` at `yst00056.ybn:0x16b8`. The 555 scripts also use `IDNO`. `LINT/LINT2` preserve user integers. Drapri registers button indices through `CG LINT2` and reads them through `CGINFO LINT2` at `yst00010.ybn:0x24`, including the title fade button. |
| **Observed**, manual and 247/290/481/500/555 | `COPY` copies attributes and pixels. `COPY2` replaces pixels at the destination. `SWAP` and `SWAP2` follow the same distinction. `X/Y/X2/Y2` select a source rectangle. `SIZE` uses nearest-neighbor scaling and `SIZE2` uses bilinear scaling. `RESIZE` adds or removes pixels at the margins. `RECTPAINT`, `RECTPAINT2` and `RECTPAINT3` replace RGB, alpha or RGBA. `REVERSE` inverts RGB. `MERGE` and `MERGE2` composite pixels at the supplied offset. The latter also applies destination opacity to its pixels. |
| **Observed**, manual and 247/290/481/500/555 | `CG MODE=0` means normal, `1` add, `2` subtract, `3` multiply, `5` screen and `6` lighten. Literal 0–3 and 5 occur in the scripts. The Neko-nin boot trace also executes `MODE=6`. |
| **Derived** | RGBA uses straight-alpha source-over with the selected channel blend for overlapping coverage. Higher Z draws later. Layer sets have isolated scratch surfaces. The software renderer has independent bounds for image data, scene backing pixels and scratch pixels. The 768 MiB scene bound is checked after each change. An image is already decoded when it is inserted, so the scene passes the bound by at most one 64 MiB image before the render stops. |
| **Observed**, read-only REA/Ghidra, Four-leaf 247, Erewhon 481, Neko-nin 555 | Each parent keeps its children in a doubly linked list sorted by signed 64-bit Z, drawn from head to tail. Insertion compares Z only, not names, numbers or creation time. 247 inserts a new layer before the first equal-Z sibling (`0x41903c`), so it draws below them. 481 (`0x463044`) and 555 (`0x42bb30`) insert it after the last one, so it draws on top. Setting Z on an existing layer re-inserts it: 247 only when the value changes (`0x418fe4`), 481 (`0x42efe4`) and 555 (`0x42ba60`) every time. |
| **Observed** compare branch only, Eroge 290 (`0x4460a5`) and euphoria 500 (`0x44e460`); **inferred** for the rest | 290 inserts before equal Z like 247 and 500 after it like 481. The renderer applies the 247 rule for setting Z to 290 and the 481 rule to 500. Whole-layer swaps and pixel-only replacements keep the layer's place; neither is checked against the engine. Making every version insert below equal Z changes the Maggot Baits and Fraternite HD titles and the SACRIFICE VILLAINS first line. |

**Capture policy, not engine behavior.** The engine accepts title input at any time. The renderer takes the title frame once every layer's visibility, opacity, position, Z and clip are unchanged after the game clock advances. Several tasks can reach the title wait at the same clock, so those checks do not count as a frame. A title that keeps changing for 512 checks is an error. Bitmap contents are not compared. **Observed**, Drapri `yst00142.ybn:0x634`: `ES.TITLE.LOOPDIRECTION` lowers the `ES.TITLE.TIP.FADE` button layers by 6 each title loop until they reach zero, so its title frame is taken after that fade.

**Derived.** The render scene is the only layer state in a render run. `CGINFO` reads `EXIST`, `X`, `Y`, `SX`, `SY`, `E`, `A`, `Z`, `LINT` and `LINT2` from it. A missing layer reads 0 in every field, as in the text VM. On all 18 sample frames, every query that found no scene layer also read 0 from the text VM's layer table.

## Text and Windows font selection

**Observed.** `FONT` supplies the face, sizes, colors, bold, antialias and draw mode to `CGACT TEXT`. Separate `CGACT TEXT` passes with a color change and an XY offset draw shadows. Neko-nin `yst00040.ybn:0x2e8–0x314` also sets `TEXT SET=1` for the outline pass. Four-leaf's `yst00067.ybn` draws onto `TX.MESW`. Later E-ris versions have separate window, backing and text-space layers.

**Observed.** Read-only REA/Ghidra traces for Eroge and Erewhon locate the glyph `CreateFontIndirectA` calls at `0x4060e1` and `0x44508c`. Their `LOGFONTA` initializers use `GlobalAlloc(0x40, 0x3c)`, so fields start at zero. Both call sites set width to zero, copy the requested face and pass the current glyph height. Non-bold is weight 400 and bold is 700. `lfPitchAndFamily`, `lfQuality`, `lfOutPrecision` and `lfClipPrecision` remain zero in this path. Eroge sets `lfCharSet=128` (`SHIFTJIS_CHARSET`) at `0x44916d`. Erewhon sets `lfCharSet=1` (`DEFAULT_CHARSET`) at `0x4673a4`. Static checks find `128` in Four-leaf (`0x43221d`) and euphoria (`0x452b2b`). Neko-nin (`0x46ca40`), Drapri (`0x46b44c`) and SACRIFICE VILLAINS (`0x46c69c`) use `1`. Maggot Baits and Fraternite HD use the Erewhon font profile. The separate `CreateFontA` call for a native child control is outside the dialogue path.

REA records for Eroge `ev_0f58eb9988a17cbfac181e7638195811d807515cb15e090abab51a087b759cc0` and `ev_be1fb67f4aa9c4e1f6cda0ae98a5fe59731eb5cc16409fb95c44c636692eba84`. REA records for Erewhon `ev_346d7fbd9402473f0cc94abedf729698cfc32302e750a488b7587c5f6149a181` and `ev_be3275f67201a0860e754151433553f37ec352a1841ee72df828ea469b87db1f`.

**Observed.** The caller passes four times the requested height in Four-leaf at `0x4222ab` and Eroge at `0x405d96` (REA `ev_9fc32068ab606b5bf4f03a9a8f9b8ab49fd30ffcf9f4ad16a27454896e63fccf`). Four-leaf's glyph path keeps weight 400. In euphoria the calls at `0x4364da` and `0x436736` use one and four times the height. Erewhon at `0x444a94` and the 555 samples use the same choice in one call. The glyph antialias flag selects the four-times path.

**Derived.** The host searches `%WINDIR%\Fonts`, then the current user's `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, by family or full face name, including names in TrueType collections. It indexes the names once per run. If the requested face is missing on Windows, it uses the engine's `LOGFONT` fields with `CreateFontIndirectW`, selects that font into a compatible DC, and reads the selected name with `GetTextFaceW`. It opens that installed face's file for software rasterization. On the Windows reference machine, Eroge's `HG丸ｺﾞｼｯｸM-PRO` resolves to `MS PGothic`. `--font-substitute requested=installed` explicitly chooses an installed face. The renderer needs the Windows font folders, so off Windows it fails at the first text it draws. A frame that draws no text needs no font. Each run prints the names and where the mapping came from. The real-frame regression pins the resulting face alongside the raw RGBA hash.

**Derived.** The 290, 481 and 500 E-ris tasks read the text and flag pairs `$59/$60`, `$122/$123`, and `$70/$71`, respectively. For the render host, `WORD` and the string-print opcode feed those pairs. The VM applies the 247 `RETURNCODE` producer/consumer scheduling rule to those tasks. The 555 titles with `es.ScenarioAddText` already populate a script queue. The 555 script bundle with inline `WORD` uses the modern pair. The 290 render clock advances during CPU polling, which lets its text task progress when it does not yield at `WAIT`. The terminal VM keeps its own scheduling and dialogue output.

**Observed.** Erewhon and Maggot Baits lay out the first message in `es.TX.BUFSET.XY`. The task reads the text layer's `CGINFO SX/SY` through `es.BT.SXY.GET`, including when the layer is disabled. It reserves 40 horizontal pixels. Its wrap check uses the current X, the inset, two character advances and spacing. The script applies punctuation rules and supplies each glyph's coordinates to `CGACT TEXT`.

| Sample | Text layer | `CGINFO` size query | Wrap comparison | First message |
|---|---:|---|---|---|
| Erewhon | 790 × 170 | `yst00004.ybn:0xe0/0xe4` | `yst00042.ybn:0x1798` | 6 glyphs on one row at Y=57 (`yst00043.ybn:0x184`) |
| Maggot Baits | 860 × 650 | `yst00000.ybn:0x307c/0x3080` | `yst00029.ybn:0x1784` | 26 and 22 glyphs at Y=55 and 94 (`yst00030.ybn:0x154`) |

**Observed.** The engine's glyph routine calls `TextOutA` in Erewhon (`0x444a54`, call site `0x444a94`) and Maggot Baits (`0x4445b4`, call site `0x4445f4`). Each uses the lead-byte table to pass one CP932 character in one or two bytes. The bytecode supplies the line breaks. REA/Ghidra records for Erewhon `ev_c5a1c95298cbd62535cdbad4949f46156bc679e8b3d62b10783100d279091eb2` and Maggot Baits `ev_cad531ff93618a64873c4eefe304521284da8da1645be6a599c49a2cb839b158`.

**Observed in the VM trace.** Both text tasks have placed their glyphs by the first `WAIT FRAME=1` after `es.TX.CLICK.PRE`. The text layer is disabled at that wait (`yst00020.ybn:0xa0` in Erewhon, `yst00007.ybn:0xa0` in Maggot Baits). The next scene iteration applies `CG E=1` (`yst00003.ybn:0x1ec` and `yst00000.ybn:0x8cc`, respectively). The same wait then sees the enabled layer with one copy of the first `WORD` in the glyph draws.

**Derived.** The renderer captures at a recognized click wait after the requested record. For a click queued by the text task, it lets the scene task return to that wait before taking the frame. The VM holds input during this iteration. Layer visibility, wrapping and glyph placement come from the running scripts. The display can include the rest of that script page.

## Stubs and open checks

| Area | Stage A behavior |
|---|---|
| Masking, transitions and transforms | `MID`, `TID/T/TA`, hardware textures and the 3D or fractional `F*` operands are logged by command, keyword and first bytecode site. Static frames use ordinary layer opacity. Transition curves, external masks and transform pivots need engine reference captures. |
| Image effects | Other blend modes keep the current mode and report the requested operation. `SIZE3/4/5` use the bilinear filter and each approximation is logged. Unknown `CGACT` effects such as `BLUR5`, `SAIDO`, `MEIDO`, `GRADATION` and extended source rectangles are logged. Missing optional images in the startup scripts get a transparent 1×1 surface and a diagnostic. An existing image that fails decoding stops the render at the caller. |
| Font effects | Fontdue uses the installed outline. Font rotation, `BNO`, Ruby, inline controls, and native antialias, spacing, gradient and outline pixel parity remain open. `SET=1` uses a one-pixel outline. `SET=11` draws at the shadow position supplied by the script. |
| Window and input | Stage A captures only the main logical canvas. Desktop resizing, extra windows, pointer events and real-time animation are outside this host. `WINDOW` uses `NO`, `CGID`, `SX` and `SY` for window 0 and logs every other operand; the samples use `ACTIVE`, `CAPTION`, `CLOSEMODE`, `E`, `FULLSCREEN`, `MINMODE`, `RESIZE`, `WSX`, `WSY` and `Z`. A `WINDOW` with another `NO` is logged and ignored. |
| Built-in text window | Scripts draw dialogue with `CGACT TEXT`. The renderer does not draw the engine's built-in text window and logs every `TEXT` operand; the samples use `CLEAR` and `OUTPUTMODE`. |

The manual covers [CG](https://yu-ris.net/manual/yu-ris/html/cg/cg.html), [CGACT](https://yu-ris.net/manual/yu-ris/html/cg/cgact.html), [CGINFO](https://yu-ris.net/manual/yu-ris/html/cg/cginfo.html), [FONT](https://yu-ris.net/manual/yu-ris/html/font/font.html) and [WINDOW](https://yu-ris.net/manual/yu-ris/html/window/window.html).

## Dependencies

`yuris-host` owns the image codecs, software compositor and font rasterizer. It calls Windows GDI only to resolve a missing installed face. `yuris-core` uses the standard library. This table lists the added crates.io dependencies at their locked versions. Licenses are from the package manifests.

| Package | Version | License | Use |
|---|---|---|---|
| `image` | 0.25.10 | MIT OR Apache-2.0 | Pixel buffers, resizing, image decoding and PNG output |
| `fontdue` | 0.9.5 | MIT OR Apache-2.0 OR Zlib | Software glyph rasterization |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 | Installed face and TrueType collection metadata |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | Windows GDI calls |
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
| `zune-core` | 0.5.3 | MIT OR Apache-2.0 OR Zlib | JPEG codec buffers and options |
| `zune-jpeg` | 0.5.15 | MIT OR Apache-2.0 OR Zlib | JPEG decoding |
