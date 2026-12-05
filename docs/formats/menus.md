# Menu definitions

The 555 VM handles `MENU`, `MENUINFO` and `MENUEND`. Native function checks
cover the pinned Drapri build. Desktop menu bars, popup selection and command
events are still unfinished. Other script versions retain the host fallback.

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

The implementation rejects boundaries that would exceed the native string
buffers. Empty IDs, repeated path separators, compound namespace assignments,
omitted INFO targets and root-leaf deletion remain unsupported. The native
root deletion path leaves stale index entries; subsequent access has no safe
contract established here. This support does not establish full window or
save/load/continue equivalence.
