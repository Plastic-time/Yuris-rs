# Menus

**Derived:** The 555 VM handles `MENU`, `MENUINFO` and `MENUEND`.
On Windows, command messages reach integer
`@132`. Desktop play binds menu bars through `WINDOW MENUID`. Popup selection
is unfinished. Other script versions retain the host fallback.

**Observed:** Native function checks cover the pinned Drapri build with
synthetic decoded operands. They do not establish full parser or game behavior.

Definitions keep raw byte identities. A leaf and directory may have the same
name. A trailing slash selects the directory. Parents must already exist.
The initial directory and `$131` namespace are `M0`. `LET $131` changes the
namespace without creating a directory or rewriting the assigned bytes.
Relative names use that namespace. `:name` and `:/name` use the root.
`./` and `../` follow the engine's menu path rules; backslashes stay in names.

`MENU` updates every supplied field, including zero values. New nodes need
`NAME` and `Z`. Existing nodes retain omitted fields. Display names and internal
keys are separate. Equal Z values keep insertion order; supplying Z again moves
the node after existing equal values.

| Field | Stored value | Initial value |
| --- | --- | --- |
| `NAME` | NUL-terminated bytes | Required for creation |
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

**Derived:** `Host::menu_definitions` receives shared 555 definitions. Their names own their
bytes and can outlive the parsed scripts. `MenuDefinitions::bar_snapshot`
accepts an already canonical ID. Desktop display changes rebuild from the
stored association and current definitions. In fullscreen mode, bar bindings
target the main window. Complete native main-window and display-recovery
paths remain unverified.

## Command events

The 555 integer `@132` starts at zero. Reads and menu definition commands keep
its value. Every game window publishes `LOWORD(wParam)` from `WM_COMMAND` to
the same slot. The latest dispatched message wins, including a command of zero.
The upper bits of the published integer are cleared.

`LET @132` stores the complete evaluated integer RHS. The native kernel setter
ignores the compound operator: `LET @132 += 3` stores 3. This differs from
ordinary variable assignment. A later window message replaces that value with
its unsigned 16-bit command.

`Host::menu_command_slot` can supply an `Rc<Cell<i64>>` shared with its window
callbacks. Headless hosts may omit it. Desktop play shares one slot across its
game windows. The VM reads this storage directly; advancing a frame does not
consume an event. Popup dispatch timing, window close notifications and full
native frame consumption remain open checks.

The implementation rejects boundaries that would exceed the native string
buffers. Empty definition/query/deletion IDs, repeated path separators, compound namespace assignments,
omitted INFO targets and root-leaf deletion remain unsupported. The native
root deletion path leaves stale index entries; subsequent access has no safe
contract established here. This support does not establish full window or
save/load/continue equivalence.
