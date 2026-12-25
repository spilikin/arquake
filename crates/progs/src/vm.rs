use std::collections::HashMap;
use std::rc::Rc;

use crate::file::{Progs, Statement, until_zero};
use crate::{Error, Result};

const RETURN: usize = 1;
const FIRST_PARAMETER: usize = 4;
const PARAMETER_STRIDE: usize = 3;
const MAX_DEPTH: usize = 128;
/// Statements a call may run before it counts as an endless loop.
const MAX_STATEMENTS: u32 = 10_000_000;
/// Results of functions like `ftos` are only valid for a while. The original
/// overwrites the previous one each time.
const TEMPORARY_STRINGS: usize = 64;

/// Instructions in the order of their codes.
#[rustfmt::skip]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
enum Op {
    Done, MulF, MulV, MulFV, MulVF, DivF, AddF, AddV, SubF, SubV,
    EqF, EqV, EqS, EqE, EqFnc, NeF, NeV, NeS, NeE, NeFnc,
    Le, Ge, Lt, Gt,
    LoadF, LoadV, LoadS, LoadEnt, LoadFld, LoadFnc, Address,
    StoreF, StoreV, StoreS, StoreEnt, StoreFld, StoreFnc,
    StorePF, StorePV, StorePS, StorePEnt, StorePFld, StorePFnc,
    Return, NotF, NotV, NotS, NotEnt, NotFnc, If, IfNot,
    Call0, Call1, Call2, Call3, Call4, Call5, Call6, Call7, Call8,
    State, Goto, And, Or, BitAnd, BitOr,
}

#[rustfmt::skip]
const OPS: [Op; 66] = {
    use Op::*;
    [
        Done, MulF, MulV, MulFV, MulVF, DivF, AddF, AddV, SubF, SubV,
        EqF, EqV, EqS, EqE, EqFnc, NeF, NeV, NeS, NeE, NeFnc,
        Le, Ge, Lt, Gt,
        LoadF, LoadV, LoadS, LoadEnt, LoadFld, LoadFnc, Address,
        StoreF, StoreV, StoreS, StoreEnt, StoreFld, StoreFnc,
        StorePF, StorePV, StorePS, StorePEnt, StorePFld, StorePFnc,
        Return, NotF, NotV, NotS, NotEnt, NotFnc, If, IfNot,
        Call0, Call1, Call2, Call3, Call4, Call5, Call6, Call7, Call8,
        State, Goto, And, Or, BitAnd, BitOr,
    ]
};

/// Accepts a statement if its instruction exists and its operands and jump
/// target are in range, so that running it needs no checks.
pub(crate) fn check(st: &Statement, index: usize, statements: usize, globals: usize) -> Result<()> {
    let op = *OPS
        .get(st.op as usize)
        .ok_or_else(|| Error::new(format!("unknown QuakeC instruction {}", st.op)))?;
    let (jump, operands) = match op {
        Op::Goto => (Some(st.a), vec![]),
        Op::If | Op::IfNot => (Some(st.b), vec![st.a]),
        _ => (None, vec![st.a, st.b, st.c]),
    };
    if let Some(offset) = jump
        && index
            .checked_add_signed(offset as i16 as isize)
            .is_none_or(|target| target >= statements)
    {
        return Err(Error::new("QuakeC jump leaves the program"));
    }
    if operands.iter().any(|&operand| operand as usize >= globals) {
        return Err(Error::new("QuakeC operand out of range"));
    }
    Ok(())
}

struct Frame {
    caller: usize,
    return_to: usize,
}

/// A call from the engine into the program.
pub struct Call {
    depth: usize,
    statements_left: u32,
}

pub enum Step {
    Done,
    /// The program wants the engine to do something. Holds the number of the
    /// function, whose parameters are ready.
    Engine(usize),
}

/// The contents of a running program, for saved games.
pub struct Memory {
    pub globals: Vec<u32>,
    pub fields: Vec<u32>,
    pub strings: Vec<Vec<u8>>,
    pub next_temporary: usize,
}

/// A running program with its variables and all entities.
///
/// Entities are numbered from 0, the world. In globals and fields, an entity
/// is stored as its number.
pub struct Vm {
    progs: Rc<Progs>,
    globals: Vec<u32>,
    /// Fields of all entities, one entity after the other.
    fields: Vec<u32>,
    /// Strings made at run time. They have negative numbers in the program.
    strings: Vec<Vec<u8>>,
    interned: HashMap<Vec<u8>, u32>,
    next_temporary: usize,
    frames: Vec<Frame>,
    saved_locals: Vec<u32>,
    function: usize,
    statement: usize,
    arguments: usize,
    self_global: usize,
    time_global: usize,
    /// Fields the frame animation instruction writes: next think, frame, think.
    state_fields: [usize; 3],
    /// The original only allows changes to the world while a map loads.
    pub world_is_writable: bool,
}

fn float(bits: u32) -> f32 {
    f32::from_bits(bits)
}

impl Vm {
    pub fn new(progs: Rc<Progs>) -> Result<Self> {
        let need = |def: Option<crate::Def>, name: &str| {
            def.map(|d| d.offset)
                .ok_or_else(|| Error::new(format!("QuakeC program has no {name}")))
        };
        // Vectors at the very end would read past the last global.
        let mut globals = progs.globals.clone();
        globals.extend([0; 3]);
        Ok(Self {
            globals,
            fields: Vec::new(),
            strings: vec![Vec::new(); TEMPORARY_STRINGS],
            interned: HashMap::new(),
            next_temporary: 0,
            frames: Vec::new(),
            saved_locals: Vec::new(),
            function: 0,
            statement: 0,
            arguments: 0,
            self_global: need(progs.global("self"), "self")?,
            time_global: need(progs.global("time"), "time")?,
            state_fields: [
                need(progs.field("nextthink"), "nextthink")?,
                need(progs.field("frame"), "frame")?,
                need(progs.field("think"), "think")?,
            ],
            world_is_writable: true,
            progs,
        })
    }

    /// Everything that changes while a program runs. Only between calls.
    pub fn memory(&self) -> Memory {
        Memory {
            globals: self.globals.clone(),
            fields: self.fields.clone(),
            strings: self.strings.clone(),
            next_temporary: self.next_temporary,
        }
    }

    /// Goes back to a state that the same program was in.
    pub fn restore(&mut self, memory: Memory) -> Result<()> {
        let size = self.progs.entity_size;
        if memory.globals.len() != self.globals.len()
            || memory.fields.is_empty()
            || !memory.fields.len().is_multiple_of(size)
            || memory.strings.len() < TEMPORARY_STRINGS
            || memory.next_temporary >= TEMPORARY_STRINGS
        {
            return Err(Error::new("the saved state belongs to another program"));
        }
        self.globals = memory.globals;
        self.fields = memory.fields;
        self.strings = memory.strings;
        self.next_temporary = memory.next_temporary;
        let kept = self.strings.iter().enumerate().skip(TEMPORARY_STRINGS);
        self.interned = kept.map(|(i, s)| (s.clone(), !(i as u32))).collect();
        Ok(())
    }

    pub fn progs(&self) -> &Progs {
        &self.progs
    }

    // Entities

    pub fn add_entity(&mut self) -> usize {
        self.fields
            .resize(self.fields.len() + self.progs.entity_size, 0);
        self.num_entities() - 1
    }

    pub fn num_entities(&self) -> usize {
        self.fields.len() / self.progs.entity_size.max(1)
    }

    pub fn clear_entity(&mut self, entity: usize) {
        let size = self.progs.entity_size;
        self.fields[entity * size..][..size].fill(0);
    }

    pub fn field(&self, entity: usize, offset: usize) -> u32 {
        self.fields[entity * self.progs.entity_size + offset]
    }

    pub fn set_field(&mut self, entity: usize, offset: usize, value: u32) {
        self.fields[entity * self.progs.entity_size + offset] = value;
    }

    // Globals

    pub fn global(&self, offset: usize) -> u32 {
        self.globals[offset]
    }

    pub fn set_global(&mut self, offset: usize, value: u32) {
        self.globals[offset] = value;
    }

    /// Number of parameters passed to the current engine function.
    pub fn arguments(&self) -> usize {
        self.arguments
    }

    pub fn parameter(&self, index: usize) -> u32 {
        self.globals[FIRST_PARAMETER + index * PARAMETER_STRIDE]
    }

    pub fn vector_parameter(&self, index: usize) -> [f32; 3] {
        let first = FIRST_PARAMETER + index * PARAMETER_STRIDE;
        std::array::from_fn(|i| float(self.globals[first + i]))
    }

    pub fn set_result(&mut self, value: u32) {
        self.globals[RETURN] = value;
    }

    pub fn set_vector_result(&mut self, value: [f32; 3]) {
        for (i, v) in value.into_iter().enumerate() {
            self.globals[RETURN + i] = v.to_bits();
        }
    }

    // Strings

    /// Unknown strings read as empty.
    pub fn string(&self, number: u32) -> &[u8] {
        let number = number as i32;
        if number < 0 {
            self.strings
                .get(!number as usize)
                .map_or(&[], Vec::as_slice)
        } else {
            self.progs
                .strings
                .get(number as usize..)
                .map_or(&[], until_zero)
        }
    }

    /// Stores a string for as long as the program runs.
    pub fn add_string(&mut self, text: &[u8]) -> u32 {
        if text.is_empty() {
            return 0;
        }
        if let Some(&number) = self.interned.get(text) {
            return number;
        }
        self.strings.push(text.to_vec());
        let number = !(self.strings.len() as u32 - 1);
        self.interned.insert(text.to_vec(), number);
        number
    }

    /// Stores a string that the program uses right away.
    pub fn add_temporary_string(&mut self, text: Vec<u8>) -> u32 {
        let slot = self.next_temporary;
        self.next_temporary = (slot + 1) % TEMPORARY_STRINGS;
        self.strings[slot] = text;
        !(slot as u32)
    }

    // Calls

    /// Prepares a call. [`Vm::run`] executes it.
    pub fn start(&mut self, function: usize) -> Result<Call> {
        let call = Call {
            depth: self.frames.len(),
            statements_left: MAX_STATEMENTS,
        };
        self.enter(function, self.statement)?;
        Ok(call)
    }

    /// Name of the function that is running.
    pub fn current_function(&self) -> &str {
        &self.progs.functions[self.function].name
    }

    /// Gives up on a call after an error, so that others can go on.
    pub fn abandon(&mut self, call: &Call) {
        while self.frames.len() > call.depth {
            self.leave();
        }
    }

    fn enter(&mut self, number: usize, return_to: usize) -> Result<()> {
        let progs = Rc::clone(&self.progs);
        let function = progs
            .functions
            .get(number)
            .filter(|f| number != 0 && f.first_statement > 0)
            .ok_or_else(|| Error::new("call of a function that does not exist"))?;
        if self.frames.len() >= MAX_DEPTH {
            return Err(Error::new("QuakeC calls are nested too deeply"));
        }
        self.frames.push(Frame {
            caller: self.function,
            return_to,
        });
        let locals = function.first_local..function.first_local + function.num_locals;
        self.saved_locals.extend_from_slice(&self.globals[locals]);

        let mut to = function.first_local;
        for (i, &size) in function.parameters.iter().enumerate() {
            let from = FIRST_PARAMETER + i * PARAMETER_STRIDE;
            self.globals.copy_within(from..from + size, to);
            to += size;
        }
        self.function = number;
        self.statement = function.first_statement as usize;
        Ok(())
    }

    fn leave(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        let function = &self.progs.functions[self.function];
        let saved = self.saved_locals.len() - function.num_locals;
        self.globals[function.first_local..][..function.num_locals]
            .copy_from_slice(&self.saved_locals[saved..]);
        self.saved_locals.truncate(saved);
        self.function = frame.caller;
        self.statement = frame.return_to;
    }

    /// Runs until the call is done or needs the engine.
    pub fn run(&mut self, call: &mut Call) -> Result<Step> {
        let progs = Rc::clone(&self.progs);
        let entity_size = progs.entity_size;
        loop {
            let at = self.statement;
            let st = progs
                .statements
                .get(at)
                .ok_or_else(|| Error::new("QuakeC function without an end"))?;
            self.statement = at + 1;
            call.statements_left -= 1;
            if call.statements_left == 0 {
                return Err(Error::new("endless loop in QuakeC"));
            }

            let (a, b, c) = (st.a as usize, st.b as usize, st.c as usize);
            let g = &mut self.globals;
            macro_rules! f {
                ($at:expr) => {
                    float(g[$at])
                };
            }
            macro_rules! set {
                ($value:expr) => {{
                    let value: f32 = $value;
                    g[c] = value.to_bits();
                }};
            }
            macro_rules! truth {
                ($value:expr) => {{
                    let value: bool = $value;
                    g[c] = f32::from(value).to_bits();
                }};
            }
            macro_rules! set_vector {
                ($value:expr) => {{
                    let value: [f32; 3] = std::array::from_fn($value);
                    for i in 0..3 {
                        g[c + i] = value[i].to_bits();
                    }
                }};
            }
            let jump = |offset: u16| at.wrapping_add_signed(offset as i16 as isize);
            let num_fields = self.fields.len();
            let field = |entity: u32, offset: u32, size: usize| {
                let (entity, offset) = (entity as usize, offset as usize);
                let index = entity.saturating_mul(entity_size).saturating_add(offset);
                if offset + size > entity_size || index.saturating_add(size) > num_fields {
                    return Err(Error::new("QuakeC uses an entity that does not exist"));
                }
                Ok(index)
            };

            match OPS[st.op as usize] {
                Op::AddF => set!(f!(a) + f!(b)),
                Op::SubF => set!(f!(a) - f!(b)),
                Op::MulF => set!(f!(a) * f!(b)),
                Op::DivF => set!(f!(a) / f!(b)),
                Op::AddV => set_vector!(|i| f!(a + i) + f!(b + i)),
                Op::SubV => set_vector!(|i| f!(a + i) - f!(b + i)),
                Op::MulV => set!(f!(a) * f!(b) + f!(a + 1) * f!(b + 1) + f!(a + 2) * f!(b + 2)),
                Op::MulFV => set_vector!(|i| f!(a) * f!(b + i)),
                Op::MulVF => set_vector!(|i| f!(b) * f!(a + i)),
                Op::BitAnd => set!((f!(a) as i32 & f!(b) as i32) as f32),
                Op::BitOr => set!((f!(a) as i32 | f!(b) as i32) as f32),
                Op::Ge => truth!(f!(a) >= f!(b)),
                Op::Le => truth!(f!(a) <= f!(b)),
                Op::Gt => truth!(f!(a) > f!(b)),
                Op::Lt => truth!(f!(a) < f!(b)),
                Op::And => truth!(f!(a) != 0.0 && f!(b) != 0.0),
                Op::Or => truth!(f!(a) != 0.0 || f!(b) != 0.0),
                Op::NotF => truth!(f!(a) == 0.0),
                Op::NotV => truth!((0..3).all(|i| f!(a + i) == 0.0)),
                Op::NotEnt | Op::NotFnc => truth!(g[a] == 0),
                Op::EqF => truth!(f!(a) == f!(b)),
                Op::NeF => truth!(f!(a) != f!(b)),
                Op::EqV => truth!((0..3).all(|i| f!(a + i) == f!(b + i))),
                Op::NeV => truth!((0..3).any(|i| f!(a + i) != f!(b + i))),
                Op::EqE | Op::EqFnc => truth!(g[a] == g[b]),
                Op::NeE | Op::NeFnc => truth!(g[a] != g[b]),
                Op::NotS => {
                    let empty = self.string(self.globals[a]).is_empty();
                    self.globals[c] = f32::from(empty).to_bits();
                }
                op @ (Op::EqS | Op::NeS) => {
                    let equal = self.string(self.globals[a]) == self.string(self.globals[b]);
                    self.globals[c] = f32::from(equal == (op == Op::EqS)).to_bits();
                }

                Op::StoreF | Op::StoreS | Op::StoreEnt | Op::StoreFld | Op::StoreFnc => g[b] = g[a],
                Op::StoreV => g.copy_within(a..a + 3, b),

                // A pointer is the index of a field among those of all entities.
                Op::Address => {
                    if g[a] == 0 && !self.world_is_writable {
                        return Err(Error::new("QuakeC changes the world"));
                    }
                    g[c] = field(g[a], g[b], 1)? as u32;
                }
                Op::StorePF | Op::StorePS | Op::StorePEnt | Op::StorePFld | Op::StorePFnc => {
                    let value = g[a];
                    *self
                        .fields
                        .get_mut(g[b] as usize)
                        .ok_or_else(|| Error::new("bad QuakeC pointer"))? = value;
                }
                Op::StorePV => self
                    .fields
                    .get_mut(g[b] as usize..)
                    .and_then(|fields| fields.get_mut(..3))
                    .ok_or_else(|| Error::new("bad QuakeC pointer"))?
                    .copy_from_slice(&g[a..a + 3]),
                Op::LoadF | Op::LoadS | Op::LoadEnt | Op::LoadFld | Op::LoadFnc => {
                    g[c] = self.fields[field(g[a], g[b], 1)?];
                }
                Op::LoadV => {
                    let from = field(g[a], g[b], 3)?;
                    g[c..c + 3].copy_from_slice(&self.fields[from..from + 3]);
                }

                Op::IfNot if g[a] == 0 => self.statement = jump(st.b),
                Op::If if g[a] != 0 => self.statement = jump(st.b),
                Op::IfNot | Op::If => {}
                Op::Goto => self.statement = jump(st.a),

                Op::Call0
                | Op::Call1
                | Op::Call2
                | Op::Call3
                | Op::Call4
                | Op::Call5
                | Op::Call6
                | Op::Call7
                | Op::Call8 => {
                    self.arguments = (st.op - Op::Call0 as u16) as usize;
                    let function = g[a] as usize;
                    let engine = progs.functions.get(function);
                    if function != 0 && engine.is_some_and(|f| f.first_statement <= 0) {
                        return Ok(Step::Engine(function));
                    }
                    self.enter(function, at + 1)?;
                }
                Op::Done | Op::Return => {
                    g.copy_within(a..a + 3, RETURN);
                    self.leave();
                    if self.frames.len() == call.depth {
                        return Ok(Step::Done);
                    }
                }
                Op::State => {
                    let entity = g[self.self_global];
                    let next = float(g[self.time_global]) + 0.1;
                    let values = [next.to_bits(), g[a], g[b]];
                    for (offset, value) in self.state_fields.into_iter().zip(values) {
                        self.fields[field(entity, offset as u32, 1)?] = value;
                    }
                }
            }
        }
    }
}
