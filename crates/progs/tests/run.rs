//! Runs small handmade programs and loads the real ones.

use std::rc::Rc;

use progs::{Progs, Step, Vm};

/// Assembles a program. Globals from 28 on are free for tests. Function 1 is
/// the test, function 2 an engine function, function 3 adds 1 to its
/// parameter.
fn program(statements: &[[i16; 4]], globals: &[(usize, u32)]) -> Vec<u8> {
    const NUM_GLOBALS: usize = 64;
    let mut strings = vec![0];
    let mut name = |text: &str| {
        let at = strings.len() as i32;
        strings.extend(text.bytes().chain([0]));
        at
    };
    let def = |kind: u16, offset: u16, name: i32| {
        let mut bytes = [kind.to_le_bytes(), offset.to_le_bytes()].concat();
        bytes.extend(name.to_le_bytes());
        bytes
    };
    let global_defs = [def(4, 28, name("self")), def(2, 29, name("time"))].concat();
    let field_defs = [
        def(2, 0, name("nextthink")),
        def(2, 1, name("frame")),
        def(6, 2, name("think")),
        def(3, 3, name("origin")),
    ]
    .concat();

    let helper = [[0, 0, 0, 0], [6, 50, 51, 52], [43, 52, 0, 0]];
    let all: Vec<[i16; 4]> = helper.iter().chain(statements).copied().collect();
    let functions: Vec<u8> = [
        ([0, 0, 0, 0, 0, 0, 0], 0),
        ([3, 40, 0, 0, name("test"), 0, 0], 0),
        ([-7, 0, 0, 0, name("random"), 0, 0], 0),
        ([1, 50, 1, 0, name("add_one"), 0, 1], 1),
    ]
    .iter()
    .flat_map(|(ints, size): &([i32; 7], u64)| {
        let ints = ints.iter().flat_map(|n| n.to_le_bytes());
        ints.chain(size.to_le_bytes()).collect::<Vec<u8>>()
    })
    .collect();
    let mut values = vec![0_u32; NUM_GLOBALS];
    values[51] = 1.0_f32.to_bits();
    for &(at, value) in globals {
        values[at] = value;
    }

    let sections: [(Vec<u8>, usize); 6] = [
        (
            all.iter().flatten().flat_map(|n| n.to_le_bytes()).collect(),
            all.len(),
        ),
        (global_defs, 2),
        (field_defs, 4),
        (functions, 4),
        (strings.clone(), strings.len()),
        (
            values.iter().flat_map(|n| n.to_le_bytes()).collect(),
            NUM_GLOBALS,
        ),
    ];
    let mut header = vec![6, 5927];
    let mut body = Vec::new();
    for (bytes, count) in sections {
        header.extend([60 + body.len() as i32, count as i32]);
        body.extend(bytes);
    }
    header.push(6);
    let mut file: Vec<u8> = header.iter().flat_map(|n: &i32| n.to_le_bytes()).collect();
    file.extend(body);
    file
}

fn vm(statements: &[[i16; 4]], globals: &[(usize, u32)]) -> Vm {
    let progs = Progs::parse(&program(statements, globals)).unwrap();
    let mut vm = Vm::new(Rc::new(progs)).unwrap();
    vm.add_entity();
    vm.add_entity();
    vm
}

fn run(vm: &mut Vm) -> progs::Result<f32> {
    let mut call = vm.start(1)?;
    loop {
        match vm.run(&mut call) {
            Ok(Step::Done) => return Ok(f32::from_bits(vm.global(1))),
            Ok(Step::Engine(function)) => {
                assert_eq!(vm.progs().functions[function].name, "random");
                vm.set_result(0.25_f32.to_bits());
            }
            Err(e) => {
                vm.abandon(&call);
                return Err(e);
            }
        }
    }
}

const RETURN: i16 = 43;
const CALL0: i16 = 51;
const CALL1: i16 = 52;

#[test]
fn calls_pass_parameters_and_keep_the_callers_locals() {
    let mut vm = vm(
        &[
            [31, 40, 4, 0],
            [CALL1, 41, 0, 0],
            [31, 1, 4, 0],
            [CALL1, 41, 0, 0],
            [RETURN, 1, 0, 0],
        ],
        &[(40, 5.0_f32.to_bits()), (41, 3), (50, 99)],
    );
    assert_eq!(run(&mut vm).unwrap(), 7.0);
    assert_eq!(vm.global(50), 99);
}

#[test]
fn engine_functions_return_values() {
    let mut vm = vm(&[[CALL0, 41, 0, 0], [RETURN, 1, 0, 0]], &[(41, 2)]);
    assert_eq!(run(&mut vm).unwrap(), 0.25);
}

#[test]
fn fields_are_written_through_pointers() {
    // self.origin = '1 2 3'; return self.origin * '1 1 1';
    let one = 1.0_f32.to_bits();
    let mut vm = vm(
        &[
            [30, 28, 40, 41],
            [38, 42, 41, 0],
            [25, 28, 40, 45],
            [2, 45, 48, 54],
            [RETURN, 54, 0, 0],
        ],
        &[
            (28, 1),
            (40, 3),
            (42, one),
            (43, 2.0_f32.to_bits()),
            (44, 3.0_f32.to_bits()),
            (48, one),
            (49, one),
            (50, one),
        ],
    );
    assert_eq!(run(&mut vm).unwrap(), 6.0);
    assert_eq!(f32::from_bits(vm.field(1, 5)), 3.0);
}

#[test]
fn errors_leave_the_interpreter_usable() {
    // An endless loop, a missing function, an entity that does not exist and a
    // write to the world.
    let bad: [(&[[i16; 4]], &str); 4] = [
        (&[[61, 0, 0, 0]], "endless"),
        (&[[CALL0, 40, 0, 0]], "does not exist"),
        (&[[24, 42, 40, 41]], "entity"),
        (&[[30, 40, 40, 41]], "world"),
    ];
    for (statements, expected) in bad {
        let mut vm = vm(statements, &[(42, 1000)]);
        vm.world_is_writable = false;
        let message = run(&mut vm).unwrap_err().to_string();
        assert!(message.contains(expected), "{message}");
        let mut again = vm.start(3).unwrap();
        assert!(matches!(vm.run(&mut again), Ok(Step::Done)));
    }
}

#[test]
fn damaged_programs_are_rejected_or_run_safely() {
    let good = program(
        &[[30, 28, 40, 41], [CALL1, 42, 0, 0], [RETURN, 1, 0, 0]],
        &[(28, 1), (42, 3)],
    );
    for len in 0..good.len() {
        assert!(Progs::parse(&good[..len]).is_err());
    }
    for at in 0..good.len() {
        for value in [0, 1, 0x7f, 0xff] {
            let mut bad = good.clone();
            bad[at] = value;
            let Ok(progs) = Progs::parse(&bad) else {
                continue;
            };
            if let Ok(mut vm) = Vm::new(Rc::new(progs)) {
                vm.add_entity();
                let Ok(mut call) = vm.start(1) else { continue };
                while let Ok(Step::Engine(_)) = vm.run(&mut call) {}
                vm.abandon(&call);
            }
        }
    }
}
