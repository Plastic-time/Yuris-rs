# MATH numerical behavior

`MATH` evaluates `SET` and, for binary operations, `SET2`. A floating
destination receives a binary64 store. Integer destinations have a separate
conversion path. This page describes numerical kernels and result storage;
it does not establish complete command or game conformance.

## Signed zero

**Observed (247, 290, 481, both 500 builds and three 555 builds).** The
floating result setter writes `FSTP qword` without comparing the result to
the previous value. Loading and storing a double preserves its zero sign
under both `0x027f` and `0x007f`. The VM therefore compares floating sparse
defaults by their bits. A stored `-0.0` must remain distinct from `+0.0`.

Representative setter locations are tied to these executable hashes:

| YSTB | SHA-256 | Floating result store |
| --- | --- | --- |
| 247 | `07f87c19c1de1ee72ee640f56b9c74c3597bf351dd696357bcddaa1548229a0f` | `0x424c52` |
| 290 | `f2fadf35c058158c09d11ffba97b554269e9f306716bcfb0426663d3cc873b73` | `0x4310d5` |
| 481 | `a2e27ed71683b760ef203b4683ec6e2e99d3d99cf5700694913ed57ebbc63aaf` | `0x456e76` |
| 500 | `d5c7579a122a9f0e22dd8cc8897ef892972026516dc78fb3c8f0f4838b1d3ed8` | `0x443ca1` |
| 555 | `a5661c0ba64c49172c3a5b576c259b32fe4fa9a046cbf6eb390a0f232c63d3d7` | `0x45469a` |

**Observed (the same ten executables).** The CRT's ATAN2 axis branches
return positive zero for `y = -0.0` and a nonnegative `x` whose sign bit
is clear, including `+0.0` and positive infinity. A finite `y` with
`x = +infinity` also returns positive zero. Negative `x`, including
`-0.0`, retains the signed-pi result for a zero `y`.

These branches do not execute FPATAN. Their result and restored control
word were checked on a 32-bit x86 CPU host. Separate control-flow traces
checked the branches. The regression uses a second ATAN2 with `x = -1`
to expose the stored zero sign through the resulting quadrant.

## Integer destination precision

**Observed (the same ten executables, at both `0x007f` and `0x027f`).**
ATAN2 can produce the same stored FLT value but different INT values.
With the already evaluated `SET2` bits `0x3ff0000000000000` (`1.0`),
two adjacent binary64 inputs produce:

| `SET` bits | Extended-precision return bits | FLT bits | Direct INT |
| --- | --- | --- | ---: |
| `0x3ff8eb245cbee3a5` | `0x3ffefffffffffffffca1` | `0x3ff0000000000000` | 0 |
| `0x3ff8eb245cbee3a6` | `0x3fff80000000000000a7` | `0x3ff0000000000000` | 1 |

The integer setter truncates the original return with `FISTP m64int`.
The floating setter uses `FSTP m64`. Inserting a binary64 store and reload
before the integer setter changes the first row to 1. The actual MATH
caller and a direct CRT-to-setter call agree on both rows.

The x86 host now takes both conversions from the unspilled hardware result.
The VM chooses the conversion from the actual variable or call-register type.
Wide results are temporary and never enter saved variables. The portable
software backend still uses binary64. These observations start at evaluated
binary64 operands; they do not establish the complete operand evaluation path.

## Hardware backend

The core defines a safe math interface and a software fallback. The host
supplies x87 kernels on x86 with FXSR and on x86-64. Each hardware kernel saves and
restores the calling thread's floating-point environment. It selects the
game's control word independently of the host's current control word.

SIN and COS select PC53 internally. Their large-angle path uses the original
scaled 80-bit range-reduction constant and FPREM1 loop. The PC24 public return
spills an inexact result to binary64 before integer conversion. Ordinary ATAN2
uses absolute operands and PC64 FPATAN, then applies the original quadrant
operations. Its masked-underflow return scales by 2^1536, stores binary64,
and shifts the significand into subnormal storage. This can differ from a
direct rounded binary64 store, including the sign of zero.

Positive finite POW uses FYL2X, FRNDINT, F2XM1 and FSCALE under the caller's
PC24 or PC53 precision. SQRT uses caller-PC FSQRT. An integer-mode integer
operand uses FILD without a binary64 intermediate. The result provides both
FST binary64 and truncating FISTP integer conversions before restoring the
thread's environment.

A frozen native CRT corpus contains 398,240 finite kernel records from ten
executables at both control words, 50,000 focused ATAN2 records, and 500 typed
setter records. Replaying those 448,740 records on the current x86-64 host
produced no binary64 differences or recorded integer-setter differences.
The repeated executable records do not count as distinct inputs. This is a
bounded numerical comparison, not whole-command or whole-game conformance.

Negative or nonfinite POW operands and nonfinite ATAN2 operands retain the
software fallback. NaN payloads, signaling NaNs, errno, unmasked exceptions
and the complete CRT error-return chain remain open. Hardware kernels do not
establish complete MATH3D, graphics or whole-game numerical equivalence.

## Remaining bit differences

**Observed, bounded comparison.** A 2026-12-02 comparison called the
original CRT functions directly in a separate 32-bit host. It did not run
the executable entry point or CRT startup. Each input began with an empty
x87 stack and a specified control word. Results were stored as binary64.
The mapped static globals were retained; error-context initialization was
outside this comparison.

Ten executables, fourteen functions and both control words produced
1,400,000 finite calls without a call error or a changed return control
word. This includes functions that the VM does not yet implement. Those
functions were compared only with corresponding Rust library operations.
Their results do not count as VM coverage.

The following historical counts are per executable, with 5,000 inputs per cell,
before the axis correction above. Repeating the input set across all ten
executables produced the same counts. The comparison used the existing
Rust formulas before destination storage, rather than full VM commands.

| Kernel | Different at `0x027f` | Different at `0x007f` |
| --- | ---: | ---: |
| SIN | 3,402 | 3,402 |
| COS | 3,391 | 3,391 |
| ATAN2 | 164 | 164 |
| POW | 222 | 202 |

The inputs include signed zeros, subnormals, values near one, binary64
approximations of pi and pi/2, very large finite angles and seeded random
values. These counts are not expected rates for game scripts or error
bounds. They describe the earlier software implementation. The software
fallback's 500 POW approximation and its proved power-of-two domain remain
as described in [VM precision](vm.md#default-version-500-precision).

**Open.** NaN payloads, signaling NaNs, domain and pole errors, errno and
the complete CRT error-return chain are not established by this host.
Some special inputs failed in this host, whose CRT startup and error
context were not initialized. Those failures were excluded rather than
treated as original numerical results. Their exact cause remains open. The ordinary
host transcendental operations do not establish bit equality with x87.
