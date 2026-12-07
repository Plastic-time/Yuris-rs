use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    rc::Rc,
};

use yuris_core::vm::{
    Effect, Error, Host, Limits, MenuDefinitions, MenuSnapshot, Program, Site, Stop,
};
use yuris_core::ybn::{
    Argument, Command, CommandArgument, Commands, Label, Labels, Script, Variable, VariableInitial,
    VariableScope, Variables,
};

type Field = (u16, u8, u8, Vec<u8>);
type Step = (u8, Vec<Field>);
const MENU: u8 = 0;
const INFO: u8 = 1;
const REMOVE: u8 = 2;
const LET: u8 = 3;
const PRINT: u8 = 4;
const ACT: u8 = 6;

fn token(kind: u8, payload: &[u8]) -> Vec<u8> {
    [
        vec![kind],
        (payload.len() as u16).to_le_bytes().to_vec(),
        payload.to_vec(),
    ]
    .concat()
}

fn number(field: u16, value: i64) -> Field {
    (field, 1, 0, token(b'L', &value.to_le_bytes()))
}

fn text(field: u16, value: &[u8]) -> Field {
    (field, 3, 0, token(b'M', &[b"\"", value, b"\""].concat()))
}

fn reference(field: u16, prefix: u8, slot: u16) -> Field {
    (
        field,
        if prefix == b'$' { 3 } else { 1 },
        0,
        token(b'H', &[vec![prefix], slot.to_le_bytes().to_vec()].concat()),
    )
}

fn define(id: &[u8], name: &[u8], z: i64) -> Step {
    (MENU, vec![text(0, id), text(1, name), number(2, z)])
}

fn query(steps: &mut Vec<Step>, id: &[u8], selectors: &[u16], string: bool) {
    let (prefix, slot) = if string { (b'$', 1001) } else { (b'@', 1000) };
    steps.push((
        LET,
        vec![
            reference(0, prefix, slot),
            if string {
                text(1, b"seed")
            } else {
                number(1, -991)
            },
        ],
    ));
    let mut fields = vec![reference(0, prefix, slot), text(1, id)];
    fields.extend(selectors.iter().map(|&field| number(field, 0)));
    steps.push((INFO, fields));
    steps.push((PRINT, vec![reference(0, prefix, slot)]));
}

#[derive(Default)]
struct Probe {
    text: Vec<Vec<u8>>,
    fallbacks: usize,
    event: Option<Rc<Cell<i64>>>,
    event_requests: usize,
    definitions: Option<Rc<RefCell<MenuDefinitions>>>,
    popups: Vec<MenuSnapshot>,
}

impl Host for Probe {
    fn menu_definitions(&mut self, definitions: Rc<RefCell<MenuDefinitions>>) {
        self.definitions = Some(definitions);
    }
    fn menu_popup(&mut self, menu: MenuSnapshot) -> io::Result<()> {
        // A host can access the shared definitions while accepting the snapshot.
        let _definitions = self.definitions.as_ref().unwrap().borrow_mut();
        self.popups.push(menu);
        Ok(())
    }
    fn menu_command_slot(&mut self) -> Option<Rc<Cell<i64>>> {
        self.event_requests += 1;
        self.event.clone()
    }
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn draws(&self) -> bool {
        true
    }
    fn text_stream(&mut self, _: Site, value: &[u8]) -> io::Result<()> {
        self.text.push(value.to_vec());
        Ok(())
    }
    fn effect(&mut self, command: &Command<'_>, _: &Script, args: &[Argument]) -> Effect {
        self.fallbacks += 1;
        match command.name {
            b"MENU" | b"MENUEND" | b"MENUACT" => Effect::Ignore,
            b"MENUINFO" if args.iter().any(|a| a.id == 0 && a.value_type == 3) => {
                Effect::EmptyStringResult
            }
            b"MENUINFO" => Effect::IntegerResult(0),
            _ => Effect::Unsupported,
        }
    }
}

/// The namespace string and menu command integer slots of each version.
fn slots(version: u32) -> (u16, u16) {
    match version {
        247 => (66, 67),
        290 => (68, 69),
        _ => (131, 132),
    }
}

fn run(version: u32, steps: Vec<Step>) -> (Result<Stop, Error>, Probe) {
    run_with_event(version, steps, None)
}

fn run_with_event(
    version: u32,
    mut steps: Vec<Step>,
    event: Option<Rc<Cell<i64>>>,
) -> (Result<Stop, Error>, Probe) {
    let definition = |name, fields: &[&'static [u8]]| Command {
        name,
        arguments: fields
            .iter()
            .map(|&name| CommandArgument {
                name,
                type_code: 0,
                flags: 0,
            })
            .collect(),
    };
    let commands = Commands {
        reserved: 0,
        commands: vec![
            definition(
                b"MENU",
                &[b"ID", b"NAME", b"Z", b"E", b"A", b"CHECK", b"CODE"],
            ),
            definition(
                b"MENUINFO",
                &[
                    b"LET", b"ID", b"NAME", b"EXIST", b"Z", b"E", b"A", b"CHECK", b"CODE",
                ],
            ),
            definition(b"MENUEND", &[b"ID"]),
            definition(b"LET", &[b"", b""]),
            definition(b"_", &[b""]),
            definition(b"END", &[]),
            definition(b"MENUACT", &[b"ID", b"CONTEXT"]),
        ],
        trailing: &[],
    };
    steps.push((5, vec![]));
    let count = steps.len() as u32;
    // 247 and 290 store each descriptor inline after its instruction.
    let inline = matches!(version, 247 | 290);
    let (mut code, mut args, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (opcode, fields) in steps {
        code.extend([opcode, fields.len() as u8]);
        code.extend(if inline { [0; 4].as_slice() } else { &[0; 2] });
        let descriptors = if inline { &mut code } else { &mut args };
        for (id, kind, assignment, payload) in fields {
            descriptors.extend(id.to_le_bytes());
            descriptors.extend([kind, assignment]);
            descriptors.extend((payload.len() as u32).to_le_bytes());
            descriptors.extend((data.len() as u32).to_le_bytes());
            data.extend(payload);
        }
    }
    let mut bytes = b"YSTB".to_vec();
    bytes.extend(version.to_le_bytes());
    if inline {
        for value in [code.len() as u32, data.len() as u32, 32 + code.len() as u32] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.resize(32, 0);
        bytes.extend(code);
        bytes.extend(data);
    } else {
        for value in [
            count,
            code.len() as u32,
            args.len() as u32,
            data.len() as u32,
            count * 4,
            0,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(code);
        bytes.extend(args);
        bytes.extend(data);
        bytes.resize(bytes.len() + count as usize * 4, 0);
    }
    let (namespace, command) = slots(version);
    let scripts = HashMap::from([(1, Script::read(bytes, &commands, Some(0)).unwrap())]);
    let labels = Labels {
        buckets: [0; 256],
        labels: vec![Label {
            name: b"SYSTEM_START",
            checksum: 0,
            instruction: 0,
            script_id: 1,
            if_depth: 0,
            loop_depth: 0,
        }],
    };
    let variables = Variables {
        variables: [
            (1000, VariableInitial::Integer(-991)),
            (1002, VariableInitial::Float(3.5)),
            (command, VariableInitial::Integer(91)),
            (1001, VariableInitial::StringExpression(b"M\x06\0\"seed\"")),
            (
                namespace,
                VariableInitial::StringExpression(b"M\x07\0\"stale\""),
            ),
        ]
        .into_iter()
        .map(|(slot, initial)| Variable {
            scope: VariableScope::Global,
            extension: 0,
            script_id: 0,
            slot,
            dimensions: vec![],
            initial,
        })
        .collect(),
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut host = Probe {
        event,
        ..Probe::default()
    };
    let result = program.run(&mut host, Limits::default());
    (result, host)
}

fn check(steps: Vec<Step>, expected: &[&[u8]]) {
    check_version(555, steps, expected);
}

fn check_version(version: u32, steps: Vec<Step>, expected: &[&[u8]]) {
    let (result, host) = run(version, steps);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(host.text, expected);
    assert_eq!(host.fallbacks, 0);
}

#[test]
fn menu_fields_keep_native_widths_and_apply_together() {
    let mut steps = vec![(
        MENU,
        vec![
            text(0, b"wide"),
            text(1, b"Wide"),
            number(2, 6),
            number(3, 255),
            number(4, 65535),
            number(5, 257),
            number(6, 0x1234_5678_9abc_def0),
        ],
    )];
    for field in [3, 5, 6, 4, 7, 8] {
        query(&mut steps, b"wide", &[field], false);
    }
    query(&mut steps, b"wide", &[2], true);
    steps.push((
        MENU,
        vec![
            text(0, b"wide"),
            text(1, b"Renamed"),
            number(3, 0),
            number(4, 0),
            number(5, 0),
            number(6, 0),
        ],
    ));
    for field in [5, 6, 7, 8] {
        query(&mut steps, b"wide", &[field], false);
    }
    query(&mut steps, b"wide", &[2], true);
    check(
        steps,
        &[
            b"1",
            b"-1",
            b"-1",
            b"6",
            b"1",
            b"1311768467463790320",
            b"Wide",
            b"0",
            b"0",
            b"0",
            b"0",
            b"Renamed",
        ],
    );
}

#[test]
fn menu_info_uses_selector_presence_and_preserves_an_unselected_target() {
    let mut steps = vec![
        define(b"item", b"Item", 9),
        (
            MENU,
            vec![
                text(0, b"item"),
                number(3, 7),
                number(4, 8),
                number(5, 2),
                number(6, 19),
            ],
        ),
    ];
    for fields in [
        &[3, 5][..],
        &[5, 6],
        &[6, 4],
        &[4, 7],
        &[7, 8],
        &[8, 2],
        &[],
        &[2],
    ] {
        query(&mut steps, b"item", fields, false);
    }
    query(&mut steps, b"item", &[], true);
    query(&mut steps, b"missing", &[], false);
    query(&mut steps, b"missing", &[], true);
    check(
        steps,
        &[
            b"1", b"7", b"8", b"9", b"2", b"19", b"-991", b"-991", b"seed", b"0", b"",
        ],
    );
}

#[test]
fn menu_namespace_and_raw_identity_resolve_relative_and_absolute_names() {
    let mut steps = vec![
        (PRINT, vec![reference(0, b'$', 131)]),
        define(b"ns/", b"Namespace", 1),
        (LET, vec![reference(0, b'$', 131), text(1, b"M0/ns")]),
        (PRINT, vec![reference(0, b'$', 131)]),
        define(b"child/", b"Child", 1),
        define(b"child/item", b"Relative", 2),
        define(b"./child/dot", b"Dot", 3),
        define(b"child/../up", b"Up", 4),
        define(b":/absolute", b"Absolute", 5),
        define(b":M0/ns/rooted", b"Rooted", 6),
        define(b"/leading", b"Leading", 7),
        define(b"\x81\x5cID", b"CP932", 8),
    ];
    for id in [
        b"child/item".as_slice(),
        b"./child/dot",
        b"up",
        b":/absolute",
        b"rooted",
        b"leading",
        b"\x81\x5cID",
    ] {
        query(&mut steps, id, &[2], true);
    }
    query(&mut steps, b"child/Item", &[3], false);
    check(
        steps,
        &[
            b"M0",
            b"M0/ns",
            b"Relative",
            b"Dot",
            b"Up",
            b"Absolute",
            b"Rooted",
            b"Leading",
            b"CP932",
            b"0",
        ],
    );
}

#[test]
fn menu_directory_identity_and_recursive_removal_are_separate_from_a_leaf() {
    let mut steps = vec![
        define(b"same", b"Leaf", 3),
        define(b"same/", b"Directory", 4),
        define(b"same/child/", b"Nested", 1),
        define(b"same/child/item", b"Item", 2),
    ];
    query(&mut steps, b"same", &[2], true);
    query(&mut steps, b"same/", &[2], true);
    steps.push((REMOVE, vec![text(0, b"same/")]));
    query(&mut steps, b"same", &[2], true);
    for id in [b"same/".as_slice(), b"same/child/", b"same/child/item"] {
        query(&mut steps, id, &[3], false);
    }
    check(steps, &[b"Leaf", b"Directory", b"Leaf", b"0", b"0", b"0"]);
}

#[test]
fn menu_z_operations_narrow_after_the_native_signed_calculation() {
    let mut steps = vec![define(b"z", b"Z", 10)];
    for (operation, operand) in [
        (1, 3),
        (2, 20),
        (3, 0),
        (0, 9),
        (4, 2),
        (4, 0),
        (0, 0x1_0000_0001),
        (0, i64::from(i32::MAX)),
        (1, 1),
    ] {
        let mut z = number(2, operand);
        z.2 = operation;
        steps.push((MENU, vec![text(0, b"z"), z]));
        query(&mut steps, b"z", &[4], false);
    }
    check(
        steps,
        &[
            b"13",
            b"1",
            b"1",
            b"9",
            b"4",
            b"4",
            b"1",
            b"2147483647",
            b"-2147483648",
        ],
    );
}

#[test]
fn earlier_menu_versions_keep_the_existing_host_contract() {
    let (result, host) = run(481, vec![define(b"item", b"Item", 1)]);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(host.fallbacks, 1);
}

#[test]
fn menu_repeated_fields_use_the_last_operand() {
    // The native parser overwrites its field-to-argument index on each visit.
    let mut steps = vec![(
        MENU,
        vec![
            text(0, b"ignored"),
            text(0, b"item"),
            text(1, b"Ignored"),
            text(1, b"Last"),
            number(2, 5),
            number(6, 1),
            number(6, 9),
        ],
    )];
    query(&mut steps, b"item", &[2], true);
    query(&mut steps, b"item", &[8], false);
    query(&mut steps, b"ignored", &[3], false);
    check(steps, &[b"Last", b"9", b"0"]);
}

#[test]
fn menu_defaults_and_updates_without_z_keep_the_definition() {
    let mut steps = vec![define(b"item", b"Item", 4)];
    for field in [5, 6, 7, 8] {
        query(&mut steps, b"item", &[field], false);
    }
    steps.push((MENU, vec![text(0, b"item"), number(3, 0)]));
    query(&mut steps, b"item", &[2], true);
    query(&mut steps, b"item", &[4], false);
    query(&mut steps, b":/M0/", &[2], true);
    check(steps, &[b"1", b"256", b"0", b"0", b"Item", b"4", b"M0"]);
}

#[test]
fn menu_z_keeps_wide_rhs_until_storage_and_rereads_signed_i32() {
    let mut steps = vec![define(b"z", b"Z", 10)];
    for (operation, rhs) in [
        (2, 0x1_0000_0001),
        (0, 0xffff_fffe),
        (1, 5),
        (4, 0x1_0000_0001),
        (0, 0x8000_0000),
    ] {
        let mut z = number(2, rhs);
        z.2 = operation;
        steps.push((MENU, vec![text(0, b"z"), z]));
        query(&mut steps, b"z", &[4], false);
    }
    check(steps, &[b"1", b"-2", b"3", b"1", b"-2147483648"]);
}

#[test]
fn menu_info_priority_covers_all_selector_pairs_in_reverse_operand_order() {
    let mut steps = vec![(
        MENU,
        vec![
            text(0, b"item"),
            text(1, b"Item"),
            number(2, 17),
            number(3, -7),
            number(4, 1234),
            number(5, -3),
            number(6, 9876),
        ],
    )];
    let selectors = [3, 5, 6, 4, 7, 8, 2];
    let values: [&[u8]; 6] = [b"1", b"-7", b"1234", b"17", b"-3", b"9876"];
    let mut expected = Vec::new();
    for (first, &value) in values.iter().enumerate() {
        for second in first + 1..selectors.len() {
            query(
                &mut steps,
                b"item",
                &[selectors[second], selectors[first]],
                false,
            );
            expected.push(value);
        }
    }
    check(steps, &expected);
}

#[test]
fn menu_event_starts_at_zero_and_keeps_full_let_values_until_reset() {
    let wide = 0x1234_5678_9abc_def0;
    check(
        vec![
            (PRINT, vec![reference(0, b'@', 132)]),
            (LET, vec![reference(0, b'@', 132), number(1, wide)]),
            (PRINT, vec![reference(0, b'@', 132)]),
            define(b"item", b"Item", 1),
            (
                INFO,
                vec![reference(0, b'@', 1000), text(1, b"item"), number(3, 0)],
            ),
            (PRINT, vec![reference(0, b'@', 132)]),
            (LET, vec![reference(0, b'@', 132), number(1, 0)]),
            (PRINT, vec![reference(0, b'@', 132)]),
            (PRINT, vec![reference(0, b'@', 132)]),
        ],
        &[
            b"0",
            b"1311768467463790320",
            b"1311768467463790320",
            b"0",
            b"0",
        ],
    );
}

#[test]
fn menu_event_let_uses_the_rhs_even_for_a_compound_operator() {
    let mut compound = reference(0, b'@', 132);
    compound.2 = 1;
    check(
        vec![
            (LET, vec![reference(0, b'@', 132), number(1, 100)]),
            (LET, vec![compound, number(1, 3)]),
            (PRINT, vec![reference(0, b'@', 132)]),
        ],
        &[b"3"],
    );
}

#[test]
fn supplied_menu_event_slot_preserves_pending_commands_and_shares_script_writes() {
    let slot = Rc::new(Cell::new(321));
    let (result, host) = run_with_event(
        555,
        vec![
            (PRINT, vec![reference(0, b'@', 132)]),
            (LET, vec![reference(0, b'@', 132), number(1, i64::MIN)]),
            (PRINT, vec![reference(0, b'@', 132)]),
        ],
        Some(slot.clone()),
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(
        host.text,
        [b"321".to_vec(), b"-9223372036854775808".to_vec()]
    );
    assert_eq!(slot.get(), i64::MIN);
    assert_eq!(host.event_requests, 1);
}

#[test]
fn earlier_versions_do_not_request_a_menu_event_slot() {
    for version in [481, 500] {
        let slot = Rc::new(Cell::new(321));
        let (result, host) = run_with_event(version, vec![], Some(slot.clone()));
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(host.event_requests, 0);
        assert_eq!(slot.get(), 321);
    }
}

#[test]
fn menu_name_query_preserves_a_floating_point_target() {
    let mut destination = reference(0, b'@', 1002);
    destination.1 = 2;
    check(
        vec![
            define(b"item", b"Item", 1),
            (
                INFO,
                vec![destination.clone(), text(1, b"item"), number(2, 0)],
            ),
            (PRINT, vec![destination]),
        ],
        &[b"3.5"],
    );
}

fn popup(id: &[u8], context: Option<i64>) -> Step {
    let mut fields = vec![text(0, id)];
    if let Some(context) = context {
        fields.push(number(1, context));
    }
    (ACT, fields)
}

#[test]
fn menu_popup_requires_exact_context_and_preserves_existing_request() {
    let mut steps = vec![
        define(b"popup/", b"Popup", 1),
        define(b"popup/item", b"First", 1),
        popup(b"popup/", Some(1)),
    ];
    for context in [
        None,
        Some(0),
        Some(-1),
        Some(2),
        Some(256),
        Some(0x1_0000_0001),
    ] {
        steps.push(popup(b"popup/", context));
    }
    steps.push(popup(b"missing/", Some(1)));
    let (result, host) = run(555, steps);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(host.popups.len(), 1);
    assert_eq!(host.popups[0].items[0].name, b"First");
    assert_eq!(host.fallbacks, 0);
}

#[test]
fn menu_popup_owns_ansi_snapshot_before_later_definition_changes() {
    let (result, host) = run(
        555,
        vec![
            define(b"popup/", b"Popup", 1),
            (
                MENU,
                vec![
                    text(0, b"popup/item"),
                    text(1, b"\x82\xa0"),
                    number(2, 1),
                    number(4, 65536),
                    number(5, 2),
                    number(6, 0x1234_5678_9abc_def0),
                ],
            ),
            (
                MENU,
                vec![
                    text(0, b"popup/hidden"),
                    text(1, b"Hidden"),
                    number(2, 2),
                    number(3, 256),
                ],
            ),
            popup(b"popup/", Some(1)),
            define(b"popup/item", b"Changed", 1),
            popup(b"popup/", Some(1)),
            (REMOVE, vec![text(0, b"popup/")]),
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(host.popups.len(), 2);
    let first = &host.popups[0];
    assert!(first.complete);
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].name, b"\x82\xa0");
    assert!(!first.items[0].enabled);
    assert!(!first.items[0].checked);
    assert_eq!(first.items[0].code, 0x9abc_def0);
    assert_eq!(host.popups[1].items[0].name, b"Changed");
    assert_eq!(host.fallbacks, 0);
}

#[test]
fn menu_popup_resolves_the_namespace_once_and_accepts_leaf_identity() {
    let (result, host) = run(
        555,
        vec![
            define(b"N/", b"Namespace", 1),
            (LET, vec![reference(0, b'$', 131), text(1, b"M0/N")]),
            define(b"same", b"Leaf", 1),
            define(b"same/", b"Directory", 2),
            define(b"same/item", b"Child", 1),
            popup(b"./same/", Some(1)),
            popup(b":M0/N/same", Some(1)),
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(host.popups.len(), 2);
    assert!(
        host.popups
            .iter()
            .all(|menu| menu.complete && menu.items.is_empty())
    );
    assert_eq!(host.fallbacks, 0);
}

#[test]
fn menu_popup_counts_the_dummy_root_before_the_recursive_budget() {
    for directories in [125, 126] {
        let mut steps = vec![define(b"budget/", b"Budget", 1)];
        for index in 0..directories {
            let id = format!("budget/d{index:03}/");
            steps.push(define(id.as_bytes(), b"Directory", index + 1));
            steps.push(define(format!("{id}item").as_bytes(), b"Leaf", 1));
        }
        steps.push(popup(b"budget/", Some(1)));
        let (result, host) = run(555, steps);
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert_eq!(host.popups.len(), 1);
        let menu = &host.popups[0];
        assert_eq!(menu.complete, directories == 125);
        assert_eq!(menu.items.len(), directories as usize);
        assert_eq!(
            menu.items.last().unwrap().children.as_ref().unwrap().len(),
            usize::from(directories == 125)
        );
        assert_eq!(host.fallbacks, 0);
    }
}

#[test]
fn menu_popup_keeps_flat_130_items_in_one_builder_call() {
    let mut steps = vec![define(b"flat/", b"Flat", 1)];
    for index in 0..130 {
        steps.push(define(
            format!("flat/item{index:03}").as_bytes(),
            b"Item",
            index + 1,
        ));
    }
    steps.push(popup(b"flat/", Some(1)));
    let (result, host) = run(555, steps);
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert_eq!(host.popups.len(), 1);
    assert!(host.popups[0].complete);
    assert_eq!(host.popups[0].items.len(), 130);
    assert_eq!(host.fallbacks, 0);
}

#[test]
fn earlier_versions_keep_menuact_on_the_host_fallback() {
    for version in [481, 500] {
        let (result, host) = run(version, vec![popup(b"missing/", Some(1))]);
        assert!(matches!(result, Ok(Stop::End)), "{result:?}");
        assert!(host.popups.is_empty());
        assert_eq!(host.fallbacks, 1);
    }
}

#[test]
fn legacy_menus_answer_queries_through_their_own_system_slots() {
    for version in [247, 290] {
        let (namespace, command) = slots(version);
        let mut compound = reference(0, b'@', command);
        compound.2 = 1;
        let mut steps = vec![(PRINT, vec![reference(0, b'$', namespace)])];
        steps.push(define(b"save", b"Save", 1));
        query(&mut steps, b"save", &[6], false);
        steps.push((MENU, vec![text(0, b"save"), number(4, 0)]));
        query(&mut steps, b"save", &[6], false);
        query(&mut steps, b"missing", &[3], false);
        steps.extend([
            define(b"sub/", b"Sub", 2),
            (LET, vec![reference(0, b'$', namespace), text(1, b"M0/sub")]),
            (PRINT, vec![reference(0, b'$', namespace)]),
            define(b"item", b"Nested", 1),
        ]);
        query(&mut steps, b":M0/sub/item", &[2], true);
        steps.extend([
            (PRINT, vec![reference(0, b'@', command)]),
            (LET, vec![reference(0, b'@', command), number(1, 100)]),
            (LET, vec![compound, number(1, 7)]),
            (PRINT, vec![reference(0, b'@', command)]),
        ]);
        let (result, host) = run_with_event(version, steps, Some(Rc::new(Cell::new(0))));
        assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
        assert_eq!(
            host.text,
            [
                b"M0".as_slice(),
                b"256",
                b"0",
                b"0",
                b"M0/sub",
                b"Nested",
                b"0",
                b"7"
            ],
            "{version}"
        );
        assert_eq!(host.fallbacks, 0, "{version}");
        assert_eq!(host.event_requests, 1, "{version}");
    }
}

fn bar_order(version: u32, steps: Vec<Step>) -> Vec<Vec<u8>> {
    let (result, host) = run(version, steps);
    assert!(matches!(result, Ok(Stop::End)), "{version}: {result:?}");
    let definitions = host.definitions.unwrap();
    let snapshot = definitions.borrow().bar_snapshot(b"M0/bar").unwrap();
    snapshot.items.into_iter().map(|item| item.name).collect()
}

#[test]
fn legacy_equal_z_goes_first_and_an_unchanged_z_keeps_the_position() {
    let base = || {
        vec![
            define(b"bar/", b"Bar", 1),
            define(b"bar/a", b"A", 5),
            define(b"bar/b", b"B", 5),
        ]
    };
    let z = |id: &[u8], z: i64| (MENU, vec![text(0, id), number(2, z)]);
    let sequences = [
        vec![],
        vec![z(b"bar/a", 5)],
        vec![z(b"bar/a", 5), z(b"bar/b", 6)],
        vec![z(b"bar/a", 5), z(b"bar/b", 6), z(b"bar/b", 5)],
    ];
    for (version, expected) in [
        (247, [b"BA", b"BA", b"AB", b"BA"]),
        (290, [b"BA", b"BA", b"AB", b"BA"]),
        (555, [b"AB", b"BA", b"AB", b"AB"]),
    ] {
        for (updates, expected) in sequences.iter().zip(expected) {
            let mut steps = base();
            steps.extend(updates.iter().cloned());
            assert_eq!(
                bar_order(version, steps).concat(),
                expected,
                "{version} after {} updates",
                updates.len()
            );
        }
    }
}

#[test]
fn four_leaf_keeps_a_dot_component_that_later_versions_remove() {
    for (version, expected) in [
        (247, [b"0".as_slice(), b"Dot child", b"1"]),
        (290, [b"1".as_slice(), b"Plain", b"1"]),
    ] {
        let mut steps = vec![define(b"x", b"Plain", 1)];
        query(&mut steps, b"./x", &[3], false);
        if version == 247 {
            steps.push(define(b"./", b"Dot", 2));
            steps.push(define(b"./x", b"Dot child", 1));
        }
        query(&mut steps, b"./x", &[2], true);
        query(&mut steps, b"d/../x", &[3], false);
        check_version(version, steps, &expected);
    }
}

#[test]
fn legacy_versions_delete_a_root_leaf_that_555_rejects() {
    let steps = || {
        let mut steps = vec![define(b":solo", b"Solo", 1)];
        query(&mut steps, b":solo", &[3], false);
        steps.push((REMOVE, vec![text(0, b":solo")]));
        query(&mut steps, b":solo", &[3], false);
        steps
    };
    for version in [247, 290] {
        check_version(version, steps(), &[b"1", b"0"]);
    }
    let (result, host) = run(555, steps());
    assert!(result.is_err());
    assert_eq!(host.text, [b"1".to_vec()]);
}

#[test]
fn eroge_keeps_menuact_on_the_host_fallback() {
    let (result, host) = run(
        290,
        vec![
            define(b"popup/", b"Popup", 1),
            define(b"popup/item", b"Item", 1),
            popup(b"popup/", Some(1)),
        ],
    );
    assert!(matches!(result, Ok(Stop::End)), "{result:?}");
    assert!(host.popups.is_empty());
    assert_eq!(host.fallbacks, 1);
}

#[test]
fn overlong_names_and_namespaces_keep_the_native_buffer_prefix() {
    // 247, 290 and 555 copy these with an unchecked strcpy and overflow.
    // The VM keeps what fits with the NUL and never splits a CP932 pair.
    let name = |prefix: usize, tail: &[u8]| [vec![b'n'; prefix], tail.to_vec()].concat();
    for version in [247, 290, 555] {
        let (namespace, _) = slots(version);
        let mut steps = vec![
            define(b"exact", &name(258, b"\x82\xa0"), 1),
            define(b"long", &name(300, b""), 2),
            define(b"pair", &name(259, b"\x82\xa0"), 3),
        ];
        for id in [b"exact".as_slice(), b"long", b"pair"] {
            query(&mut steps, id, &[2], true);
        }
        steps.push((MENU, vec![text(0, b"exact"), text(1, &name(400, b""))]));
        query(&mut steps, b"exact", &[2], true);
        steps.extend([
            (
                LET,
                vec![reference(0, b'$', namespace), text(1, &name(300, b""))],
            ),
            (PRINT, vec![reference(0, b'$', namespace)]),
            (
                LET,
                vec![
                    reference(0, b'$', namespace),
                    text(1, &name(254, b"\x82\xa0")),
                ],
            ),
            (PRINT, vec![reference(0, b'$', namespace)]),
            (LET, vec![reference(0, b'$', namespace), text(1, b"M0")]),
        ]);
        query(&mut steps, b"long", &[3], false);
        check_version(
            version,
            steps,
            &[
                &name(258, b"\x82\xa0"),
                &name(260, b""),
                &name(259, b""),
                &name(260, b""),
                &name(255, b""),
                &name(254, b""),
                b"1",
            ],
        );
    }
}

#[test]
fn ids_and_paths_fit_each_version_native_buffers() {
    // 247 and 290 copy IDs and resolved paths into 1024-byte globals.
    // 555 uses 256-byte buffers. The original overflows past either size.
    let a = |count: usize| vec![b'a'; count];
    let nested = |depth: usize| b"aaa/".repeat(depth);
    for (version, capacity) in [(247, 1024), (290, 1024), (555, 256)] {
        // The longest absolute ID, and a relative ID whose `M0/` path is the
        // longest, still resolve. So does the deepest 4-byte directory chain.
        let mut steps = Vec::new();
        query(
            &mut steps,
            &[b":".as_slice(), &a(capacity - 2)].concat(),
            &[3],
            false,
        );
        query(&mut steps, &a(capacity - 4), &[3], false);
        let depth = capacity / 4 - 1;
        steps.extend((1..=depth).map(|level| define(&nested(level), b"d", 1)));
        query(&mut steps, &nested(depth), &[3], false);
        check_version(version, steps, &[b"0", b"0", b"1"]);
        for id in [
            [b":".as_slice(), &a(capacity - 1)].concat(),
            a(capacity - 3),
        ] {
            let mut steps = Vec::new();
            query(&mut steps, &id, &[3], false);
            let (result, host) = run(version, steps);
            assert!(result.is_err(), "{version}");
            assert!(host.text.is_empty(), "{version}");
        }
    }
}

#[test]
fn legacy_pop_of_a_one_byte_first_component_leaves_the_empty_path() {
    // In 247 and 290, `../` that removes a one-byte first component runs
    // the resolver's index below zero. Later components land in the ID copy
    // before the result buffer, so the path stays empty. A trailing slash
    // still selects a directory. 555 removes the component.
    let steps = || {
        let mut steps = vec![define(b":/a/", b"A", 1), define(b":/a/../b", b"B", 2)];
        for id in [b":/b".as_slice(), b":/a/../c", b":/a/../c/", b":/ab/../b"] {
            query(&mut steps, id, &[3], false);
        }
        steps
    };
    for version in [247, 290] {
        check_version(version, steps(), &[b"0", b"1", b"0", b"0"]);
    }
    check_version(555, steps(), &[b"1", b"0", b"0", b"1"]);
}
