# Sound

## Numeric arguments

**Observed (247, 290, 481, 500, 555).** Each title's YSCM argument record
contains a numeric validation flag. The shared argument decoder checks the
supplied values before the SOUND, SOUNDEND or SOUNDINFO handler can change
anything. Out-of-range values fail the command; they are not clamped.

| Argument domain | 247 flag | 290 / 500 flag | 481 / 555 flag | Check |
| --- | ---: | ---: | ---: | --- |
| START, RESTART, END | 0 | 0 | 0 | No numeric range check |
| FADE, LOOP | 1 | 1 | 1 | Signed 64-bit value >= 0 |
| NO, where present | 2 | 2 | Absent | Signed 64-bit value >= 1 |
| E, PLAY, PAUSE where present, query selectors | 3 | 3 | 3 | Unsigned low 32 bits <= 1 |
| VOLUME | 9 | 11 | 12 | Unsigned low 32 bits <= 256 |
| PAN, PITCH, SPEED | 11 | 13 | 14 | Unsigned low 32 bits <= 512 |

**Observed (247, 290, 481, 500, 555).** The bounded checks subtract the table's
minimum from the low DWORD and compare unsigned. They ignore the high DWORD.
For example, 4294967297 passes the E/PLAY/PAUSE range check. The subsequent
PLAY test still compares the complete 64-bit value with 1.

**Observed (247, 290, 500).** Floating operands convert to signed 64-bit integers
with x87 rounding set to truncate toward zero. NaN and overflow produce the
integer-indefinite value, `i64::MIN`. The argument guard then tests that
integer. Numeric assignment tags are stored by the shared parser but are not
read by these sound handlers.

**Observed.** Native argument decoder locations are 247 `0x4134a0`,
290 `0x413ca0`, 481 `0x4297d5`, selected 500 `0x41cf3d` and
555 `0x4253d9`. The 247 min/max tables are `0x47f160/0x47f1c0`;
290 `0x4b05a0/0x4b0600`; 481 `0x5b65a0/0x5b6600`;
selected 500 `0x5845a0/0x584600`;
555 `0x59b5c0/0x59b620`. Floating-to-integer entries are
247 `0x4100e4`, 290 `0x411220` and selected 500 `0x41a5a4`.

## Open

**Inferred.** The virtual host must choose deterministic sound update points;
native script and sound threads can race between a completed command and a
query in the same script round. Command execution, decoding and playback are
being reconstructed separately. These notes do not yet claim sound playback
support.
