# MATH3D

This command computes sprite position and scale. The two inspected handlers
are Erewhon 481 and Drapri 555, identified in the
[executable table](README.md#executables-behind-the-addresses).

## Original handlers

| YSTB | Observed in static REA/Ghidra 12.1.4 |
| --- | --- |
| 481, Erewhon | Opcode `0x3e` is registered at `0x45f106` with handler `0x449080`. The operand parser is called at `0x449094`, and the presence tests are at `0x4490a4–0x4490c3`. The arithmetic begins at `0x44a017`. Calls at `0x44a311–0x44a34a` set the four outputs through `0x456e0c`. |
| 555, Drapri | Opcode `0x3d` is registered at `0x463386` with handler `0x4466c8`. The operand parser is called at `0x4466d4`, and the presence tests are at `0x4466e4–0x446703`. The command calls `0x446a10` with `ECX=0` at `0x446714`. The calculation publishes four doubles at `0x447d21–0x447d45`, and the command copies them out at `0x446719–0x4469e8`. |

481 evidence for the handler and arithmetic is
`ev_c9c0145ba66ccfc870ebd7dd3e07ffc76a1682a3a7b96682389a3a703bbadcee`
and `ev_81ad5b022315e8d1c065636a66e7723095fef30986ea818ea712bb8513c0e848`.
555 evidence for the command and calculation is
`ev_9c52e09a20289cb52c4ffa865f40d869778efd71930ff5266dac5e3bae45737d`
and `ev_eafe2abd734811e34c51258797e5d40db550345d6e8d763c56e7d5689b7c5097`.

## Operands

**Observed.** Both versions take the variable slot from each argument and
address its linear storage using zero-based indices. A missing operand
returns successfully. Reads beyond the array use zero. Each output at
`FLT[31..34]` has its own bounds check. `INT` is read-only for this
command, and `FLT` cells outside those four outputs retain their values.
The ordinary reads use the integer or double backing pointer directly.
Both versions call the integer getter for in-range INT[3] on a system
slot and discard the result.

**Derived.** The names below describe their role in the equations and in
the E-ris callers. In Erewhon, `yst00040:0x5230` calls the command and the
next four assignments return the coordinates and scale. In Drapri,
`yst00169:0x1850` calls it and also forwards several input cells unchanged.

| INT cells | Role |
| --- | --- |
| 1, 2 | Group keys. Their equality determines whether the reference contributes an offset. |
| 4 | Selects the reference for unequal groups. |
| 5, 6 | Canvas width and height. |
| 7 | Any nonzero value selects screen-space placement. |

| FLT cells | Role |
| --- | --- |
| 3, 4, 5 | Camera translation X, Y and depth. |
| 6, 7, 8 | Scene X, Y and depth in the camera calculation. |
| 9, 10 | Shared X/Y offset. Unequal groups add it back after projection. |
| 11, 12 | Screen offset X/Y, scaled per axis. |
| 13, 14, 15 | Primary reference position X, Y and depth. |
| 16, 17 | Sprite scale percentages before depth scaling. |
| 18, 19 | Sprite pivot in pixels. |
| 20, 21 | Scene scale percentages X/Y. |
| 22, 23, 24 | Secondary reference translation X/Y and depth. |
| 25, 26 | Secondary reference pivot corrections X/Y. |
| 27 | Base projection depth. |
| 28, 29, 30 | Extra camera translation X/Y and depth. Both calculators load these cells. |
| 31, 32, 33, 34 | Output X, Y, scale X and scale Y. |

## Calculation

**Derived from each instruction sequence.** For `INT[7] != 0`, each
axis uses `reference_position - pivot * sprite_percent / 100` and
returns the original sprite percentage.

Otherwise, let `f[n]` mean `FLT[n]` and define the camera and sprite
zoom as follows:

```text
depth      = f[5] + f[30]
zoom(z)    = 2 ^ ((f[27] - z + depth) / 100)
cameraZoom = zoom(f[8])
spriteZoom = zoom(f[15])
```

For each axis, divide its scene percentage by 100. Add the two camera
translations, apply this axis scale, and subtract the result and the
shared offset from the scene position. Multiply that difference by
`cameraZoom`. Add half the canvas dimension and the scaled screen
offset. Equal groups then proceed to the pivot correction.

Unequal groups add `shared_offset * cameraZoom`. For mode zero they add
`(primary_position * axis_scale - pivot) * spriteZoom`. For other modes
they replace `spriteZoom` with `zoom(f[24])` and add
`((primary_position + secondary_translation) * axis_scale - pivot -
secondary_pivot) * spriteZoom`. The final correction added to either
axis is `pivot * (100 - sprite_percent) * spriteZoom / 100`. The final
size percentage is `sprite_percent * spriteZoom`.

**Observed.** The handlers compute translations and products followed by
the scale and pivot corrections above. The only transcendental calls are
the CRT power routines, at `0x46bae9` in 481 and `0x470489` in 555, with
base 2. There are zero angle operands, trigonometric calls, clipping or
backface tests along the command path. The only divisor is the double
literal 100, including when the canvas or any scale is zero. In 555 the
internal helper also accepts `ECX=1` to clear the four X/Y camera
translations. The command wrapper supplies zero.

**Observed (481 and 555).** The arithmetic uses x87 with doubles in storage and uses
`FILD` on the signed 64-bit canvas dimensions. The normal CRT x87
control word is `0x027f` (53-bit precision, nearest). For a type-2 output,
the setter stores a double. The native output setter also has a type-1
branch using `FISTP` with the rounding control set to truncate, and it
calls the error formatter with `0x18b14` for other output types. Ordinary
INT and FLT declarations allocate separate buffers. The handlers have
no type guard on their input loads. An ordinary wrong-typed variable can
therefore reach an unallocated buffer before the setter. The VM reports
an invalid storage type when such an input would be read.

**Host implementation.** The portable VM uses `f64` and `exp2`. Exact powers of two
are covered by the arithmetic tests. Last-bit agreement with the original
x87 CRT near extreme exponents remains unverified.

**Observed (500).** Its selected 99-command table has no MATH3D entry.
The default main-thread 24-bit exception therefore does not change this
481/555 projection. See [the VM precision rules](vm.md#default-version-500-precision).
