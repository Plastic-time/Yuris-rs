use std::{collections::HashMap, io};

use yuris_core::vm::{Host, Limits, Program, Site, Stop};
use yuris_core::ybn::{Commands, Label, Labels, Script, Variables};

#[derive(Default)]
struct Capture(Vec<Vec<u8>>);

impl Host for Capture {
    fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn text_stream(&mut self, _: Site, text: &[u8]) -> io::Result<()> {
        self.0.push(text.to_vec());
        Ok(())
    }

    fn draws(&self) -> bool {
        true
    }
}

fn run_247(first: &[u8]) -> Vec<Vec<u8>> {
    let mut table = b"YSCM".to_vec();
    for word in [247u32, 2, 0] {
        table.extend(word.to_le_bytes());
    }
    table.extend(b"_\0\x01\0\0\0END\0\0");
    table.extend([0; 37 + 256]);
    let commands = Commands::read(&table).unwrap();
    let expressions = [first, b"M\x03\0\"A\"", b"H\x03\0$9\0"];
    let mut instructions = Vec::new();
    let mut resources = Vec::<u8>::new();
    for (index, expression) in expressions.into_iter().enumerate() {
        instructions.extend([0, 1]);
        instructions.extend((index as u32 + 1).to_le_bytes());
        instructions.extend([0, 0, 3, 0]);
        instructions.extend((expression.len() as u32).to_le_bytes());
        instructions.extend((resources.len() as u32).to_le_bytes());
        resources.extend(expression);
    }
    instructions.extend([1, 0, 4, 0, 0, 0]);
    let mut bytes = b"YSTB".to_vec();
    for word in [
        247u32,
        instructions.len() as u32,
        resources.len() as u32,
        32 + instructions.len() as u32,
    ] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.resize(32, 0);
    bytes.extend(instructions);
    bytes.extend(resources);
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
        variables: Vec::new(),
    };
    let program = Program {
        scripts: &scripts,
        commands: &commands,
        labels: &labels,
        variables: &variables,
        script_index: None,
    };
    let mut host = Capture::default();
    assert_eq!(
        program.run(&mut host, Limits::default()).unwrap(),
        Stop::End
    );
    host.0
}

#[test]
fn a_247_lead_byte_copies_the_terminator_and_keeps_the_next_append_separate() {
    // The native formatter's length is 1, but its output loop copies 82 00.
    // After appending A, strlen($57) remains 1 and the next output is 82 00.
    assert_eq!(
        run_247(b"M\x04\0\"\x82\0\""),
        [b"\x82\0".to_vec(), b"A".to_vec(), b"\x82\0".to_vec()]
    );
}

#[test]
fn a_247_trailing_byte_that_is_also_a_lead_does_not_copy_the_terminator() {
    assert_eq!(
        run_247(b"M\x04\0\"\x82\xe0\""),
        [b"\x82\xe0".to_vec(), b"A".to_vec(), b"\x82\xe0A".to_vec()]
    );
}

#[test]
fn a_247_ordinary_nul_ends_the_output_before_the_next_append() {
    assert_eq!(
        run_247(b"M\x06\0\"a\0bb\""),
        [b"a".to_vec(), b"A".to_vec(), b"aA".to_vec()]
    );
}
