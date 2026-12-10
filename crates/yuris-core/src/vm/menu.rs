use super::native::{Operands, lead};
use super::value::{self, Bytes, Value};
use super::{Fault, Host, Program, State, destination_bytes};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Node {
    path: Vec<u8>,
    directory: bool,
    name: Bytes<'static>,
    z: i64,
    enabled: i8,
    active: i16,
    checked: i8,
    code: i64,
}

/// MENU behavior that differs between the native versions. Four-leaf (247)
/// and Eroge (290) were read in their command handlers; 555 is Drapri.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    /// `$` system slot holding the prefix of relative IDs.
    pub(super) namespace: u16,
    /// `@` system slot that receives the low word of WM_COMMAND.
    pub(super) command: u16,
    /// 247 and 290 insert a node before siblings with the same Z and leave
    /// it in place when an update keeps its Z. 555 inserts after them and
    /// moves the node on every Z update.
    before_equal_z: bool,
    /// 247 keeps `./` as a literal component. 290 and 555 skip it.
    literal_dot: bool,
    /// 555 deletes a root leaf through a separate index that it leaves
    /// stale. 247 and 290 only unlink the node from its parent.
    stale_root_leaf: bool,
    /// 290 also has MENUACT, but it keeps the raw cursor position and no
    /// sample uses it, so only 555 gives the command to the VM.
    popup: bool,
    /// Bytes, NUL included, of the buffers that hold an ID and its resolved
    /// path. 247 and 290 use 1024-byte globals, 555 256-byte buffers.
    id_capacity: usize,
    /// In 247 and 290, `../` that removes a one-byte first component runs
    /// the result index below zero. The rest of the path is written into the
    /// ID copy in front of the result, which stays empty.
    short_pop_empties: bool,
}

impl Layout {
    pub(super) fn for_version(version: u32) -> Option<Self> {
        let legacy = Self {
            namespace: 66,
            command: 67,
            before_equal_z: true,
            literal_dot: true,
            stale_root_leaf: false,
            popup: false,
            id_capacity: 1024,
            short_pop_empties: true,
        };
        Some(match version {
            247 => legacy,
            290 => Self {
                namespace: 68,
                command: 69,
                literal_dot: false,
                ..legacy
            },
            555 => Self {
                namespace: 131,
                command: 132,
                before_equal_z: false,
                literal_dot: false,
                stale_root_leaf: true,
                popup: true,
                id_capacity: 256,
                short_pop_empties: false,
            },
            _ => return None,
        })
    }
}

pub(super) struct Menus<'a> {
    pub(super) layout: Layout,
    pub(super) namespace: Bytes<'a>,
    pub(super) command: Rc<Cell<i64>>,
    pub(super) definitions: Rc<RefCell<MenuDefinitions>>,
}

/// Mutable menu definitions, independent of any displayed Windows menu.
pub struct MenuDefinitions {
    // Filtering this ordered table by parent preserves native sibling order.
    nodes: Vec<Node>,
}

/// The materialized entries of one explicit Windows menu rebuild.
pub struct MenuSnapshot {
    pub items: Vec<MenuItem>,
    /// False when the native menu counter reaches 128, including reserved roots.
    pub complete: bool,
}

pub struct MenuItem {
    pub name: Vec<u8>,
    pub enabled: bool,
    pub checked: bool,
    pub code: u32,
    pub children: Option<Vec<MenuItem>>,
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, Fault> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(bytes.len())
        .map_err(Fault::Allocation)?;
    result.extend_from_slice(bytes);
    Ok(result)
}

fn c_string<'a>(value: Bytes<'a>, capacity: usize) -> Result<Bytes<'a>, Fault> {
    let bytes = value.get();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    if end >= capacity {
        return Err(Fault::Unsupported("menu string exceeds native buffer"));
    }
    prefix(value, end)
}

/// Keeps the longest whole-character prefix that fits `capacity` with its NUL.
/// 247, 290 and 555 copy NAME and the namespace with an unchecked strcpy and
/// overflow the heap buffer. The VM truncates instead.
fn truncated<'a>(value: Bytes<'a>, capacity: usize) -> Result<Bytes<'a>, Fault> {
    let bytes = value.get();
    let mut end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    if end >= capacity {
        let mut kept = 0;
        loop {
            let next = kept + if lead(bytes[kept]) { 2 } else { 1 };
            if next >= capacity {
                break;
            }
            kept = next;
        }
        end = kept;
    }
    prefix(value, end)
}

fn prefix<'a>(value: Bytes<'a>, end: usize) -> Result<Bytes<'a>, Fault> {
    if end == value.get().len() {
        Ok(value)
    } else {
        Bytes::owned(copy(&value.get()[..end])?)
    }
}

fn separators(bytes: &[u8]) -> Result<Vec<usize>, Fault> {
    let mut result = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'/' {
            result.try_reserve(1).map_err(Fault::Allocation)?;
            result.push(index);
        }
        index += if lead(bytes[index]) { 2 } else { 1 };
    }
    if index != bytes.len() {
        return Err(Fault::Unsupported("incomplete menu character"));
    }
    Ok(result)
}

impl<'a> Menus<'a> {
    pub(super) fn new(layout: Layout, command: Option<Rc<Cell<i64>>>) -> Result<Self, Fault> {
        let mut nodes = Vec::new();
        nodes.try_reserve_exact(1).map_err(Fault::Allocation)?;
        nodes.push(Node {
            path: copy(b"M0")?,
            directory: true,
            name: Bytes::Borrowed(b"M0"),
            z: 0,
            enabled: 1,
            active: 256,
            checked: 0,
            code: 0,
        });
        Ok(Self {
            layout,
            namespace: Bytes::Borrowed(b"M0"),
            command: command.unwrap_or_else(|| Rc::new(Cell::new(0))),
            definitions: Rc::new(RefCell::new(MenuDefinitions { nodes })),
        })
    }

    /// Whether the VM, rather than the host fallback, runs this command.
    pub(super) fn owns(&self, command: &[u8]) -> bool {
        match command {
            b"MENU" | b"MENUINFO" | b"MENUEND" => true,
            b"MENUACT" => self.layout.popup,
            _ => false,
        }
    }

    pub(super) fn set_namespace(&mut self, value: Bytes<'a>) -> Result<(), Fault> {
        self.namespace = truncated(value, 256)?;
        Ok(())
    }

    pub(super) fn window_id(&self, value: Bytes<'a>) -> Result<Vec<u8>, Fault> {
        let value = c_string(value, self.layout.id_capacity)?;
        if value.get().is_empty() {
            Ok(Vec::new())
        } else {
            self.resolve(value).map(|(path, _)| path)
        }
    }

    fn resolve(&self, id: Bytes<'a>) -> Result<(Vec<u8>, bool), Fault> {
        let id = c_string(id, self.layout.id_capacity)?;
        let id = id.get();
        if id.is_empty() {
            return Err(Fault::Unsupported("empty menu ID"));
        }
        let mut index = 0;
        let mut special = false;
        while index < id.len() {
            special |= matches!(id[index], b'.' | b':' | b'/');
            index += if lead(id[index]) { 2 } else { 1 };
        }
        if index != id.len() {
            return Err(Fault::Unsupported("incomplete menu character"));
        }
        let (namespace, id) = if let Some(rest) = id.strip_prefix(b":") {
            (b"".as_slice(), rest.strip_prefix(b"/").unwrap_or(rest))
        } else {
            (self.namespace.get(), id.strip_prefix(b"/").unwrap_or(id))
        };
        let length = namespace.len() + usize::from(!namespace.is_empty()) + id.len();
        if length >= self.layout.id_capacity {
            return Err(Fault::Unsupported("menu path exceeds native buffer"));
        }
        let mut path = Vec::new();
        path.try_reserve_exact(length).map_err(Fault::Allocation)?;
        path.extend_from_slice(namespace);
        if !namespace.is_empty() {
            path.push(b'/');
        }
        path.extend_from_slice(id);
        if !special {
            return Ok((path, false));
        }

        let slashes = separators(&path)?;
        let mut components: Vec<&[u8]> = Vec::new();
        components
            .try_reserve_exact(slashes.len() + 1)
            .map_err(Fault::Allocation)?;
        let mut start = 0;
        let mut emptied = false;
        for end in slashes.iter().copied().chain([path.len()]) {
            let part = &path[start..end];
            let followed = end < path.len();
            if part.is_empty() {
                if followed {
                    return Err(Fault::Unsupported("empty menu path component"));
                }
            } else if part == b"." && followed && !self.layout.literal_dot {
                // The native resolver removes ./, but preserves a final dot.
            } else if part == b".." && followed {
                let one_byte_first = matches!(components.as_slice(), [only] if only.len() == 1);
                emptied |= self.layout.short_pop_empties && one_byte_first;
                components.pop();
            } else {
                if part.contains(&b' ') {
                    return Err(Fault::Invalid("space in menu path"));
                }
                components.push(part);
            }
            start = end + 1;
        }
        let trailing_slash = slashes.last() == path.len().checked_sub(1).as_ref();
        if emptied {
            return Ok((Vec::new(), trailing_slash));
        }
        let mut result = Vec::new();
        result
            .try_reserve_exact(path.len())
            .map_err(Fault::Allocation)?;
        for part in components {
            if !result.is_empty() {
                result.push(b'/');
            }
            result.extend_from_slice(part);
        }
        let directory = trailing_slash && !result.is_empty();
        Ok((result, directory))
    }
}

impl MenuDefinitions {
    fn find(&self, path: &[u8], directory: bool) -> Option<usize> {
        self.nodes
            .iter()
            .position(|node| node.directory == directory && node.path == path)
    }

    fn insert(&mut self, node: Node, before_equal_z: bool) -> Result<(), Fault> {
        self.nodes.try_reserve(1).map_err(Fault::Allocation)?;
        let index = self
            .nodes
            .partition_point(|old| old.z < node.z || (!before_equal_z && old.z == node.z));
        self.nodes.insert(index, node);
        Ok(())
    }

    /// Uses an already canonical ID. Reapplying the namespace changes its meaning.
    pub fn bar_snapshot(&self, canonical: &[u8]) -> Result<MenuSnapshot, Fault> {
        let index = self
            .nodes
            .iter()
            .position(|node| node.path == canonical)
            .ok_or(Fault::Invalid("missing window menu"))?;
        let mut calls = 0;
        let (items, complete) = self.build(index, &mut calls)?;
        Ok(MenuSnapshot { items, complete })
    }

    fn child(&self, index: usize, parent: &[u8]) -> bool {
        let path = &self.nodes[index].path;
        let mut slash = None;
        let mut offset = 0;
        while offset < path.len() {
            if path[offset] == b'/' {
                slash = Some(offset);
            }
            offset += if lead(path[offset]) { 2 } else { 1 };
        }
        slash.is_some_and(|end| &path[..end] == parent)
    }

    fn build(&self, index: usize, calls: &mut usize) -> Result<(Vec<MenuItem>, bool), Fault> {
        *calls += 1;
        let mut items = Vec::new();
        if *calls > 127 {
            return Ok((items, false));
        }
        let parent = &self.nodes[index];
        if !parent.directory {
            return Ok((items, true));
        }
        for index in 0..self.nodes.len() {
            let node = &self.nodes[index];
            if !self.child(index, &parent.path) || node.enabled == 0 {
                continue;
            }
            let submenu = node.directory
                && !node.name.get().is_empty()
                && (0..self.nodes.len()).any(|child| self.child(child, &node.path));
            let (children, complete) = if submenu {
                let (children, complete) = self.build(index, calls)?;
                (Some(children), complete)
            } else {
                (None, true)
            };
            items.try_reserve(1).map_err(Fault::Allocation)?;
            items.push(MenuItem {
                name: copy(node.name.get())?,
                enabled: node.active != 0 && !node.name.get().is_empty(),
                checked: node.checked == 1,
                code: node.code as u32,
                children,
            });
            if !complete {
                return Ok((items, false));
            }
        }
        Ok((items, true))
    }
}

/// The menu table of an engine version that has menu commands. The caller
/// only dispatches here when it has one.
fn menu_table<'s, 'a>(state: &'s State<'a>) -> Result<&'s Menus<'a>, Fault> {
    state
        .menus
        .as_ref()
        .ok_or(Fault::Unsupported("menu commands in this engine version"))
}

fn z_value(old: i64, rhs: i64, assignment: u8) -> i64 {
    let value = match assignment {
        0 => rhs,
        1 => old.wrapping_add(rhs),
        2 => old.wrapping_sub(rhs).max(1),
        3 => old.wrapping_mul(rhs).max(1),
        4 if rhs != 0 => old.wrapping_div(rhs).max(1),
        _ => old,
    };
    i64::from(value as i32)
}

pub(super) fn execute<'a>(
    program: &Program<'a>,
    state: &mut State<'a>,
    input: &Operands<'a, '_>,
    host: &mut impl Host,
) -> Result<(), Fault> {
    // Parse every operand once, in script order. Repeated fields replace the
    // earlier field index, after evaluating the earlier expression as well.
    let mut arguments = Vec::new();
    arguments
        .try_reserve_exact(input.args.len())
        .map_err(Fault::Allocation)?;
    let mut target = None;
    for arg in input.args {
        let name = input
            .command
            .arguments
            .get(usize::from(arg.id))
            .ok_or(Fault::Invalid("menu operand ID"))?
            .name;
        if name == b"LET" {
            target = Some(
                value::evaluate(
                    state.precision,
                    state.rules,
                    destination_bytes(input.script, arg)?,
                    |place| program.read(state, input.id, place),
                )?
                .place()?,
            );
        } else {
            let value = program.evaluate(
                state,
                input.id,
                arg.value_type,
                destination_bytes(input.script, arg)?,
            )?;
            arguments.push((name, value, arg.assignment));
        }
    }
    let argument = |name: &[u8]| arguments.iter().rev().find(|entry| entry.0 == name);
    let id = argument(b"ID")
        .ok_or(Fault::Unsupported("omitted menu ID"))?
        .1
        .clone()
        .string()?;
    let menus = menu_table(state)?;
    let layout = menus.layout;
    let (path, directory) = menus.resolve(id)?;
    match input.command.name {
        b"MENU" => {
            let name: Option<Bytes<'static>> = argument(b"NAME")
                .map(|entry| {
                    let value = truncated(entry.1.clone().string()?, 261)?;
                    Bytes::owned(copy(value.get())?)
                })
                .transpose()?;
            let z = argument(b"Z")
                .map(|entry| Ok((entry.1.int_at(state.rules)?, entry.2)))
                .transpose()?;
            let mut fields = [None; 4];
            for (field, name) in fields
                .iter_mut()
                .zip([b"E".as_slice(), b"A", b"CHECK", b"CODE"])
            {
                *field = argument(name)
                    .map(|entry| entry.1.int_at(state.rules))
                    .transpose()?;
            }
            let mut menus = menu_table(state)?.definitions.borrow_mut();
            let found = menus.find(&path, directory);
            let mut node = if let Some(index) = found {
                menus.nodes.remove(index)
            } else {
                let name = name.clone().ok_or(Fault::Invalid("new menu needs NAME"))?;
                let (rhs, assignment) = z.ok_or(Fault::Invalid("new menu needs Z"))?;
                let z = z_value(1, rhs, assignment);
                if z == -1 {
                    return Err(Fault::Invalid("new menu Z sentinel"));
                }
                if let Some(&slash) = separators(&path)?.last()
                    && menus.find(&path[..slash], true).is_none()
                {
                    return Err(Fault::Invalid("missing menu parent"));
                }
                Node {
                    path,
                    directory,
                    name,
                    z,
                    enabled: 1,
                    active: 256,
                    checked: 0,
                    code: 0,
                }
            };
            let previous_z = node.z;
            if found.is_some()
                && let Some((rhs, assignment)) = z
            {
                node.z = z_value(node.z, rhs, assignment);
            }
            if let Some(name) = name {
                node.name = name;
            }
            if let Some(value) = fields[0] {
                node.enabled = value as i8;
            }
            if let Some(value) = fields[1] {
                node.active = value as i16;
            }
            if let Some(value) = fields[2] {
                node.checked = value as i8;
            }
            if let Some(value) = fields[3] {
                node.code = value;
            }
            // Without Z the node keeps its position among equal-Z siblings.
            // The 247 and 290 Z setters also return early for the same Z.
            if let Some(index) = found
                && (z.is_none() || (layout.before_equal_z && node.z == previous_z))
            {
                menus.nodes.insert(index, node);
                Ok(())
            } else {
                menus.insert(node, layout.before_equal_z)
            }
        }
        b"MENUACT" => {
            let menu = {
                let menus = menu_table(state)?.definitions.borrow();
                let Some(index) = menus.nodes.iter().position(|node| node.path == path) else {
                    return Ok(());
                };
                let context = argument(b"CONTEXT")
                    .map(|entry| entry.1.int_at(state.rules))
                    .transpose()?
                    .unwrap_or(0);
                if context != 1 {
                    return Ok(());
                }
                // The popup bank reserves its dummy MENUSET root first. A
                // partial builder result is still queued by the handler.
                let mut calls = 1;
                let (items, complete) = menus.build(index, &mut calls)?;
                MenuSnapshot { items, complete }
            };
            host.menu_popup(menu).map_err(Fault::Host)
        }
        b"MENUEND" => {
            let mut menus = menu_table(state)?.definitions.borrow_mut();
            if let Some(index) = menus.find(&path, directory) {
                if layout.stale_root_leaf && !directory && separators(&path)?.is_empty() {
                    return Err(Fault::Unsupported(
                        "native root menu deletion leaves a stale index",
                    ));
                }
                menus.nodes.remove(index);
                if directory {
                    menus.nodes.retain(|node| {
                        !node
                            .path
                            .strip_prefix(path.as_slice())
                            .is_some_and(|tail| tail.starts_with(b"/"))
                    });
                }
            }
            Ok(())
        }
        b"MENUINFO" => {
            let place = target.ok_or(Fault::Unsupported("omitted MENUINFO target"))?;
            let current = program.read(state, input.id, &place)?;
            let menus = menu_table(state)?.definitions.borrow();
            let Some(index) = menus.find(&path, directory) else {
                let empty = match current {
                    Value::String(_) => Value::EMPTY,
                    Value::Float(_) => Value::Float(0.0),
                    Value::Integer(_) => Value::Integer(0),
                };
                drop(menus);
                return program.store(state, input.id, &place, empty);
            };
            let node = &menus.nodes[index];
            let selected = [
                b"EXIST".as_slice(),
                b"E",
                b"A",
                b"Z",
                b"CHECK",
                b"CODE",
                b"NAME",
            ]
            .into_iter()
            .find(|name| argument(name).is_some());
            let Some(selected) = selected else {
                return Ok(());
            };
            let result = match selected {
                b"NAME" if matches!(current, Value::String(_)) => Value::String(node.name.clone()),
                b"NAME" => return Ok(()),
                _ if matches!(current, Value::String(_)) => {
                    return Err(Fault::Invalid("numeric MENUINFO target"));
                }
                b"EXIST" => Value::Integer(1),
                b"E" => Value::Integer(i64::from(node.enabled)),
                b"A" => Value::Integer(i64::from(node.active)),
                b"Z" => Value::Integer(node.z),
                b"CHECK" => Value::Integer(i64::from(node.checked)),
                b"CODE" => Value::Integer(node.code),
                _ => unreachable!(),
            };
            drop(menus);
            program.store(state, input.id, &place, result)
        }
        _ => unreachable!(),
    }
}
