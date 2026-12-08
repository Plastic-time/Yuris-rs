# Menus

**Derived:** The 247, 290 and 555 VMs handle `MENU`, `MENUINFO` and `MENUEND`.
The 555 VM also handles `MENUACT`. On Windows, command messages reach integer
`@67` in 247, `@69` in 290 and `@132` in 555. Desktop play binds menu bars
through `WINDOW MENUID` and queues 555 `MENUACT CONTEXT=1` for the frame tail.
481 and 500 retain the host fallback.

**Observed:** Native function checks cover the pinned Drapri build with
synthetic decoded operands. They do not establish full parser or game behavior.
The 247 and 290 differences below come from disassembly only.

Definitions keep raw byte identities. A leaf and directory may have the same
name. A trailing slash selects the directory. Parents must already exist.
The initial directory and `$131` namespace are `M0`. `LET $131` changes the
namespace without creating a directory or rewriting the assigned bytes.
Relative names use that namespace. `:name` and `:/name` use the root.
`./` and `../` follow the engine's menu path rules; backslashes stay in names.

`MENU` updates every supplied field, including zero values. New nodes need
`NAME` and `Z`. Existing nodes retain omitted fields. Display names and internal
keys are separate. In 555, equal Z values keep insertion order; supplying Z
again moves the node after existing equal values. 247 and 290 differ; see
[Four-leaf and Eroge](#four-leaf-and-eroge).

| Field | Stored value | Initial value |
| --- | --- | --- |
| `NAME` | NUL-terminated bytes, at most 260 | Required for creation |
| `Z` | Signed 32-bit result, stored as an integer | Required for creation |
| `E` | Signed byte | 1 |
| `A` | Signed 16-bit integer | 256 |
| `CHECK` | Signed byte | 0 |
| `CODE` | Signed 64-bit integer | 0 |

Z assignment and addition keep the low 32 bits. Subtraction, multiplication
and nonzero division first clamp signed 64-bit results below 1, then narrow.
Division by zero preserves Z. A new node cannot use the -1 creation sentinel.
Repeated fields use the last operand, after evaluating operands in script order.

`MENUINFO` selects the first present field in this order:
`EXIST`, `E`, `A`, `Z`, `CHECK`, `CODE`, `NAME`. Selector values do not enable
or disable the query. Existing nodes without a selector leave the target alone.
Missing nodes write numeric zero or an empty string. NAME only writes string
targets. Numeric queries support integer and floating-point targets.

`MENUEND` removes the selected definition and a directory's descendants.
Definition changes do not update an existing native menu snapshot.

## Four-leaf and Eroge

**Derived, disassembly of the pinned Four-leaf (247) and Eroge (290) builds:**
Their `MENU`, `MENUEND` and `MENUINFO` handlers (Four-leaf `0x424c90`,
`0x424ed0`, `0x425010`; Eroge `0x431104`, `0x431b8c`, `0x431f50`) keep the
same tree, field widths, initial values, Z arithmetic, creation errors and
`MENUINFO` order as 555. Each starts with an `M0` directory and namespace
(Four-leaf `0x430640`, Eroge `0x446ed8`). These points differ:

| | Four-leaf 247 | Eroge 290 | Drapri 555 |
| --- | --- | --- | --- |
| Namespace string | `$66` | `$68` | `$131` |
| Command integer | `@67` | `@69` | `@132` |
| New node next to equal Z | Before them | Before them | After them |
| Update that keeps Z | Stays in place | Stays in place | Moves after equal Z |
| `./` in an ID | Literal component | Skipped | Skipped |
| `../` after a one-byte first component | Empty path | Empty path | Removes it |
| Deleting a root leaf | Unlinks it | Unlinks it | Unsupported |
| ID and path buffers | 1024 bytes | 1024 bytes | 256 bytes |
| `MENUACT` | Not in the command table | Host fallback | VM |

The sibling insert stops at the first node whose Z is not lower (Four-leaf
`0x419066`, Eroge `0x44608c`). The Z setters return early when Z does not
change (Four-leaf `0x418fe4`, Eroge `0x41e394`). The Four-leaf resolver
(`0x404cc8`) only pops `../`; Eroge's (`0x41b608`) also skips `./`.
Both delete a node by unlinking it from its parent, without a separate index.

When `../` removes a one-byte first component, as in `:/a/../b`, both
resolvers move the result index below zero (Four-leaf `0x404ea2`, Eroge
`0x41b8d9`). The rest of the path goes into the handler's ID copy, which sits
just before its result buffer. The resolved path stays empty, and a trailing
slash still selects a directory. The VM follows this. Its result
holds while this ID and the handler's earlier IDs stay under 512 bytes.
`WINDOW MENUID` resolves into the window record instead, so the same underflow
overwrites the fields before it. The VM treats that ID as an empty `MENUID`.

The window procedures publish `LOWORD(wParam)` of every `WM_COMMAND` to the
command integer (stores at Four-leaf `0x42c1cd` and Eroge `0x4427a8`). `LET` on that slot
stores the evaluated RHS (Four-leaf `0x42380a`, Eroge `0x42f727`). Neither
version has the 555 size-reset entry. Their `WM_SYSCOMMAND` handlers
(Four-leaf `0x42c3fc`, Eroge `0x442a4c`) mask the command with `0xfff0` and
only act on `SC_CLOSE`, `SC_MAXIMIZE` and, in Eroge, `SC_SCREENSAVE`. A
system command of 30001 leaves the command integer unchanged and reaches the
default handler. Desktop play routes 30001 to the slot only for 555.

`WINDOW MENUID` (Four-leaf `0x42b3ab`, Eroge `0x43c1f4`) stores the resolved
ID and rebuilds the bar with the same 127-call builder. In fullscreen mode
the native binder attaches the bar to a separate popup window (Four-leaf
`0x40657c`, Eroge `0x407eb8`). Desktop play attaches it to the main window,
as for 555.

**Observed in the sample scripts:** Both games define a bar of system
commands before the title. The label that defines it also sets a script flag
to 0, and the script runs `WINDOW MENUID` only when that flag is nonzero. The
original games therefore show no menu bar. The same script task reads each
entry's `A` with `MENUINFO` before it acts on F1 to F10 (save, load, screen,
skip, log, auto play and three settings pages). The earlier host fallback
answered 0, so these checks always failed. They now read the definitions.
Pressing these keys in desktop play has not been tested.

The 290 `MENUACT` handler (`0x4318dc`) keeps the raw cursor position without
the 555 presenter offset. No sample uses it, so it stays on the host fallback.
Eroge's `TRAY MENUID` also remains unsupported.

## Desktop menu bars

**Derived:** `WINDOW MENUID` resolves the supplied name once against the current namespace.
The window retains that canonical association. Later namespace changes do not
rewrite it. Binding an empty string detaches the target window's menu.
A missing nonempty definition fails before destroying the previous bank; the
stored association has already changed.

**Observed:** The bar uses the first matching leaf or directory in sibling order. A selected
leaf produces an empty bar. Entries with `E=0` are omitted. `A=0` disables an
entry, and only `CHECK=1` checks it. `CODE` supplies the low 32 bits of the menu
ID. An empty label
produces a disabled separator and suppresses its children. A directory with
raw children creates a submenu even when all those children are omitted by E.

**Derived:** Labels use the Windows ANSI menu API without re-encoding.

**Observed:** Game HWNDs share one bar bank. Rebinding destroys the previous bank.
Another HWND can retain its now-invalid old handle. Empty detachment also
destroys the shared bank and detaches only the requested window. Definition
edits leave existing OS snapshots alone until an explicit rebuild.

**Observed:** The builder permits 127 calls, including the root. This is not an item limit:
130 ordinary leaf entries use one call. At the 128th call the partial bank
remains allocated, the old HWND attachment is retained, and the binder returns
normally without attaching the new root.

**Derived:** `MenuSnapshot::complete` marks that cutoff.

**Derived:** `Host::menu_definitions` receives the shared 247, 290 or 555 definitions. Their names own their
bytes and can outlive the parsed scripts. `MenuDefinitions::bar_snapshot`
accepts an already canonical ID. Desktop display changes rebuild from the
stored association and current definitions. In fullscreen mode, bar bindings
target the main window. Complete native main-window and display-recovery
paths remain unverified.

## Context menus

**Observed:** The pinned 555 `MENUACT` handler resolves ID against the current
namespace and selects the first matching leaf or directory. Only an existing
definition with an exactly equal signed 64-bit `CONTEXT=1` rebuilds and queues
the popup. A missing definition, omitted CONTEXT or another value returns
normally and preserves any previous queued popup.

**Observed:** The popup uses a separate shared bank with a dummy `MENUSET`
root and submenu. Its counter starts at one before building the requested
tree. A root with 125 nonempty child directories completes at counter 127;
the next directory reaches 128 and leaves a partial submenu. Both results
remain queued. A flat tree of 130 leaves uses one builder call after the dummy
root. Definition edits leave this snapshot unchanged until another request.

**Observed:** Request coordinates subtract the stored presenter offsets from
the screen pointer, with 32-bit wrapping. The function-level checks provide
declared cursor API inputs and seed those offset globals. They do not measure
a complete display-mode transition.

**Derived:** The native frame tail calls `TrackPopupMenu` with
`TPM_RETURNCMD | TPM_RIGHTBUTTON`, clears the pending flag after it returns,
then posts `WM_COMMAND` to the main HWND even for a zero cancellation result.
The main message pump publishes the low 16 bits on its next dispatch. This
ordering follows the inspected frame consumer; its complete native main-window
path has not been executed by these checks.

**Derived:** `Host::menu_popup` receives an owned snapshot. Desktop play
materializes it immediately and captures the pointer using the offset last
written by the main window's painter. Cached `WM_PAINT` redraws update this
same storage; ordinary windowed paints reset it to zero. The popup opens after
presentation before the next input poll. A replacement request overwrites the queued snapshot. The menu bank
survives selection or cancellation until another request or shutdown.
Headless and capture hosts accept snapshots without opening a menu.

A failed desktop pointer query returns an I/O error. The native handler
ignores that API failure; an initialized-coordinate contract for that case
has not been established. Complete native frame, main-window shutdown and
display-recovery equivalence remain unverified.

## Command events

The 555 integer `@132` starts at zero. The 247 and 290 command integers
follow the same rules, apart from the size-reset entry. Reads and menu definition commands keep
its value. Every game window publishes `LOWORD(wParam)` from `WM_COMMAND` to
the same slot. The latest dispatched message wins, including a command of zero.
The upper bits of the published integer are cleared.

**Observed, pinned Drapri 555:** Window creation at `0x4573c0` adds a
size-reset entry to the main window's system menu. It inserts a separator at
position zero, then item 30001 at position zero. The label uses the ANSI menu
API with CP932 bytes. The native insertion and redraw return values are ignored.

**Observed:** The normally initialized main HWND publishes 30001 for an exact
32-bit `WM_SYSCOMMAND` value of 30001. The handler compares this value before
masking standard system commands. Values such as `0x10007531` leave the previous
64-bit event unchanged, even though their low 16 bits are 30001.
The exact command clears the previous upper bits.

**Derived:** The common game-window callback at `0x45c9c8` reaches the same
`0x45d2e8` handler for secondary game windows. The special event branch does not
test the window number. Desktop play installs the menu entry once on the 555
main window and routes this system command from all its game windows to the
shared slot. The script handles the resulting size-reset event.

The native branch also requests device recovery for two graphics-backend
flags. Full native device recovery remains unverified. The unused native
menu-item data is not reproduced; the host initializes that field to zero.

`LET @132` stores the complete evaluated integer RHS. The native kernel setter
ignores the compound operator: `LET @132 += 3` stores 3. This differs from
ordinary variable assignment. A later window message replaces that value with
its unsigned 16-bit menu command or the exact size-reset system command.

`Host::menu_command_slot` can supply an `Rc<Cell<i64>>` shared with its window
callbacks. Headless hosts may omit it. Desktop play shares one slot across its
game windows. The VM reads this storage directly; advancing a frame does not
consume an event. The context-menu ordering above is derived from the native
frame consumer. Full native frame consumption remains an open check.

## Closing game windows

**Observed, pinned Drapri 555:** A direct `WM_CLOSE` destroys the initialized
main HWND in modes 0, 1 and 2. It bypasses the `CLOSEMODE` system-command gate,
marks the native registration slot absent and posts `WM_QUIT` during destruction.
Mode 1 does not open a confirmation for this direct message.

**Observed:** `SC_CLOSE` uses `wParam & 0xfff0`. Mode 0 sets the script's close
request and keeps the HWND alive. Mode 2 sets a separate process-exit flag before
forwarding to `DefWindowProc`. High 16 bits can make Windows keep the HWND even
though this exit flag is set.

**Derived:** The request and exit flags survive a later change of the window's
close mode.

**Derived:** The common callback applies these rules to secondary game windows.
Mode 3 forwards `SC_CLOSE` and destroys the secondary HWND on direct `WM_CLOSE`
without posting `WM_QUIT`. Its view is retired before the next input frame.
The secondary native construction experiment stopped at an unresolved system
breakpoint; its dynamic close behavior remains unverified.

Desktop play enables this routing for 555 game windows. Exit requests also end
movie-opening waits. Direct destruction of any mode other than 3 ends the game;
destroying a mode-3 secondary window leaves it running. Releasing host resources
does not post a quit message for the next host on the same thread.
Close messages delivered during a confirmation are collected again when it
returns. Destroyed secondary views are retired before input queries, and quit
messages from that call are consumed before another host starts.
If the main HWND is destroyed during a popup, the queued popup is consumed and
its result is not posted to that dead owner. The native frame consumer attempts
the post and ignores its failure; complete shutdown tracing remains unverified.
Script `DIALOG` calls also collect close events before returning a value.
If the application closed, the host returns `VisualResult::Closed`; the VM
stops before assigning dialog outputs or executing another command. This also
applies to input dialogs and consumes their pending quit message.

**Derived, pinned 555 builds:** Mode 1 supplies `0x44` to `MessageBoxA`, with
Yes/No buttons and the information icon flag. Its static default prompt is
`終了します。よろしいですか？`. Only `IDNO` (7) cancels closing. Other results,
including zero on API failure, follow the exit/default branch after clearing
the temporary flags and reloading the window's close mode.

| Build | System-command function | MessageBoxA call |
| --- | --- | --- |
| Drapri | `0x45d2e8` | `0x45d550` |
| NEKO-NIN disc | `0x45d2a4` | `0x45d50c` |
| NEKO-NIN Steam | `0x45d15c` | `0x45d3c4` |
| SACRIFICE VILLAINS | `0x45d678` | `0x45d8e0` |

**Derived, pinned 555 builds:** Before the mode-1 confirmation, the caller
requests cursor recovery. If the cursor is hidden, its helper clears the main
window's idle-start flag and queues a show operation. An already visible cursor
keeps its existing idle interval. The helpers are Drapri `0x43d1d8`, NEKO-NIN disc
`0x43cf58`, NEKO-NIN Steam `0x43cf54` and SACRIFICE VILLAINS `0x43d44c`.
Drapri's input update `0x40fef0` consumes the queued operation through `0x43d200`.

Desktop play restores this state for 555 confirmations from either game window.
The next input update restores the selected cursor in every open view. The
mouse mode, timeout and event settings remain intact. Other close routes and
older versions keep their existing cursor behavior. Tests declare dialog results;
cursor appearance during a real modal loop remains unverified.

Desktop play uses these default parameters and return handling for 555.
Its confirmation caption is the application title loaded from `ysbin\yscfg.ybn`,
also used for the initial main window. These config producers read the caption
length at `+0x4c` and bytes at `+0x4e`. They append a NUL, check that the C-string
prefix is at most 128 bytes, copy it to the application buffer, and replace an
empty string with one ASCII space.

| Build | Config producer | Application caption |
| --- | --- | --- |
| Drapri | `0x463938` | `0x6607a0` |
| NEKO-NIN disc | `0x463ee0` | `0x66a2c0` |
| NEKO-NIN Steam | `0x463d98` | `0x668ca0` |
| SACRIFICE VILLAINS | `0x463d4c` | `0x661dc0` |

Each window's initializer copies its title into the window object at `+0x1d`.
Drapri's `WINDOW CAPTION` handler (`0x455de4`) updates that copy and sends
`WM_SETTEXT`; it does not replace the application title. Desktop play retains
the application caption separately for confirmations on both main and secondary
windows. The 555 startup path checks the byte limit before creating a window
and stops at the first NUL before decoding CP932. It avoids the native producer's
unchecked temporary-buffer copy. Other versions retain their existing caption
fallback and confirmation parameters.

Runtime `WINDOW CAPTION` and `DIALOG STR/CAPTION` stop at the first NUL
before CP932 decoding. `WINDOWINFO CAPTION` returns the same prefix stored
in the window. Bytes after that terminator cannot make an otherwise valid
caption or message fail decoding. Invalid bytes before it still produce an
error. This follows the native C-string boundary used by
[`WM_SETTEXT`](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-settext)
and [`MessageBoxA`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-messageboxa).

**Derived, pinned Drapri 555:** The inspected references write the application
caption during config loading (`0x463938`). Window creation copies it, and the
close confirmation reads it. `WINDOW CAPTION` changes the window's copy.
`DIALOG CAPTION/STR` supplies each script dialog's title and message. The close
prompt itself is a fixed literal at `0x87d974`. No additional runtime producer
for the application caption or close prompt is established by these references.

**Derived, pinned Drapri 555:** Before the `WINDOW` setter, the operand parser
(`0x4255e5`) checks `CLOSEMODE` against 0..3 using only its low DWORD. The setter
then sign-extends its low byte at `0x4566bb` and writes window `+0x1a`. The main
window additionally requires 0..2 (`0x456cef`). Thus `0x100000001` selects
confirmation mode 1, but 257 fails before the setter. Desktop play applies
the low-DWORD conversion for 555 and keeps older versions' existing validation.

**Derived, pinned Drapri 555:** The close handler sets `0x87229c` around its
message box. The main round (`0x404164`) checks it before input and task work.
The confirmation call itself does not change the inactivity flag or the four
clock bases. `WM_ACTIVATE` updates the window's active byte and requests a
repaint (`0x45d2b4`); the input update polls the inactivity compensator later.
A confirmation entered without a pending clock pause therefore does not itself
remove its duration from running `TIMECOUNT` clocks. The host likewise adds no
unconditional confirmation pause. Existing inactivity and enabled caption-move
compensation remain separate.

The dialog remains deferred. Actual modal activation and input timing,
interactions with a pending clock pause, sound effects, close-mode changes
during the dialog, complete native shutdown, display recovery and other
versions' native close behavior remain unverified. Tests intercept the dialog
API boundary; they do not establish real modal-loop timing.

Four-leaf 247, Eroge 290 and Drapri 555 copy `NAME` and the namespace with an
unchecked `strcpy`, into heap buffers of 261 and 256 bytes. A longer value
overflows the original. Drapri, for example, allocates a new node's name with
`malloc(0x105)` and then copies it at `0x46B748`.
The VM keeps the longest prefix that fits with its NUL instead: 260 and 255
bytes, without splitting a CP932 character. IDs and resolved paths that would
not fit the native buffers with their NUL are rejected. Those buffers hold
1024 bytes in 247 and 290 (Four-leaf `0x496620`, `0x496a20`; Eroge `0x4ccd00`,
`0x4cd100`) and 256 bytes in 555. In 247 and 290, IDs containing `/`, `.` or
`:` also pass a shorter scratch buffer (Four-leaf `0x4926c0`, Eroge
`0x4c43e0`) that a long ID overruns. The VM follows the 1024-byte limit and
does not model that overrun. Empty definition/query/deletion IDs, repeated path separators, compound namespace assignments,
omitted INFO targets and 555 root-leaf deletion remain unsupported. Empty or omitted
MENUACT IDs are also unsupported. The native
root deletion path leaves stale index entries; subsequent access has no safe
contract established here. This support does not establish full window or
save/load/continue equivalence.
