use std::collections::HashMap;

use crate::{Error, Result};

const VERSION: i32 = 6;
const HEADER_SIZE: usize = 60;
const MAX_PARAMETERS: usize = 8;
/// Globals below this hold the return value and the parameters of calls.
const RESERVED_GLOBALS: usize = 28;
/// Types of variables that belong in saved games carry this bit.
const SAVED: u16 = 1 << 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Void,
    String,
    Float,
    Vector,
    Entity,
    Field,
    Function,
    Pointer,
    /// Elements of arrays, which only other compilers name.
    Element,
}

impl Kind {
    fn new(raw: u16) -> Result<Self> {
        Ok(match raw & !SAVED {
            0 => Self::Void,
            1 => Self::String,
            2 => Self::Float,
            3 => Self::Vector,
            4 => Self::Entity,
            5 => Self::Field,
            6 => Self::Function,
            7 => Self::Pointer,
            10 => Self::Element,
            _ => return Err(Error::new("unknown variable type")),
        })
    }

    fn size(self) -> usize {
        if self == Self::Vector { 3 } else { 1 }
    }
}

/// Where a named variable or entity field is stored.
#[derive(Clone, Copy, Debug)]
pub struct Def {
    pub kind: Kind,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Statement {
    pub op: u16,
    pub a: u16,
    pub b: u16,
    pub c: u16,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    /// Not positive for functions of the engine. Zero means that the engine
    /// has to find the function by name.
    pub first_statement: i32,
    pub(crate) first_local: usize,
    pub(crate) num_locals: usize,
    /// Size of each parameter in globals.
    pub(crate) parameters: Vec<usize>,
}

/// A loaded program. Statements only refer to globals that exist.
pub struct Progs {
    /// Checksum of the engine interface the program was compiled for.
    pub interface: i32,
    pub functions: Vec<Function>,
    pub(crate) statements: Vec<Statement>,
    pub(crate) globals: Vec<u32>,
    pub(crate) strings: Vec<u8>,
    pub(crate) entity_size: usize,
    global_defs: HashMap<String, Def>,
    field_defs: HashMap<String, Def>,
    function_names: HashMap<String, usize>,
}

fn section(data: &[u8], offset: i32, count: i32, size: usize) -> Result<&[u8]> {
    let range = || {
        let start = usize::try_from(offset).ok()?;
        let len = usize::try_from(count).ok()?.checked_mul(size)?;
        data.get(start..start.checked_add(len)?)
    };
    range().ok_or_else(|| Error::new("section lies outside the program file"))
}

fn ints<const N: usize>(record: &[u8]) -> [i32; N] {
    let words = record.as_chunks::<4>().0;
    std::array::from_fn(|i| i32::from_le_bytes(words[i]))
}

fn shorts<const N: usize>(record: &[u8]) -> [u16; N] {
    let halves = record.as_chunks::<2>().0;
    std::array::from_fn(|i| u16::from_le_bytes(halves[i]))
}

fn name_at(strings: &[u8], offset: i32) -> Result<String> {
    let bytes = usize::try_from(offset)
        .ok()
        .and_then(|start| strings.get(start..))
        .ok_or_else(|| Error::new("name lies outside the program file"))?;
    Ok(until_zero(bytes).iter().map(|&b| b as char).collect())
}

pub(crate) fn until_zero(bytes: &[u8]) -> &[u8] {
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..len]
}

fn defs(data: &[u8], strings: &[u8], len: usize) -> Result<HashMap<String, Def>> {
    let mut defs = HashMap::new();
    for record in data.as_chunks::<8>().0 {
        let [kind, offset] = shorts(record);
        let [_, name] = ints(record);
        let (kind, offset) = (Kind::new(kind)?, offset as usize);
        if offset + kind.size() > len {
            return Err(Error::new("variable lies outside the program's data"));
        }
        // The first definition wins, later ones are mostly unnamed constants.
        defs.entry(name_at(strings, name)?)
            .or_insert(Def { kind, offset });
    }
    Ok(defs)
}

impl Progs {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let header = data
            .get(..HEADER_SIZE)
            .ok_or_else(|| Error::new("not a QuakeC program"))?;
        let [
            version,
            interface,
            statements,
            num_statements,
            global_defs,
            num_global_defs,
            field_defs,
            num_field_defs,
            functions,
            num_functions,
            strings,
            num_strings,
            globals,
            num_globals,
            entity_size,
        ] = ints(header);
        if version != VERSION {
            return Err(Error::new(format!(
                "QuakeC program has version {version}, expected {VERSION}"
            )));
        }

        let strings = section(data, strings, num_strings, 1)?.to_vec();
        let globals: Vec<u32> = section(data, globals, num_globals, 4)?
            .as_chunks()
            .0
            .iter()
            .map(|&word| u32::from_le_bytes(word))
            .collect();
        if globals.len() < RESERVED_GLOBALS {
            return Err(Error::new("QuakeC program has too few globals"));
        }
        let entity_size =
            usize::try_from(entity_size).map_err(|_| Error::new("bad entity size"))?;
        let global_defs = section(data, global_defs, num_global_defs, 8)?;
        let field_defs = section(data, field_defs, num_field_defs, 8)?;

        let statements: Vec<Statement> = section(data, statements, num_statements, 8)?
            .as_chunks::<8>()
            .0
            .iter()
            .map(|record| {
                let [op, a, b, c] = shorts(record);
                Statement { op, a, b, c }
            })
            .collect();
        for (i, statement) in statements.iter().enumerate() {
            crate::vm::check(statement, i, statements.len(), globals.len())?;
        }

        let functions: Vec<Function> = section(data, functions, num_functions, 36)?
            .as_chunks::<36>()
            .0
            .iter()
            .map(|record| {
                let [first_statement, first_local, num_locals, _, name, _, count] = ints(record);
                let sizes = &record[28..28 + MAX_PARAMETERS];
                let bad = || Error::new("broken function in QuakeC program");
                let index = |n: i32| usize::try_from(n).map_err(|_| bad());
                let (first_local, num_locals) = (index(first_local)?, index(num_locals)?);
                let parameters: Vec<usize> = sizes
                    .get(..index(count)?)
                    .ok_or_else(bad)?
                    .iter()
                    .map(|&size| size as usize)
                    .collect();
                let used = num_locals.max(parameters.iter().sum());
                if first_statement >= num_statements
                    || first_local + used > globals.len()
                    || parameters.iter().any(|&size| size > 3)
                {
                    return Err(bad());
                }
                Ok(Function {
                    name: name_at(&strings, name)?,
                    first_statement,
                    first_local,
                    num_locals,
                    parameters,
                })
            })
            .collect::<Result<_>>()?;

        let mut function_names = HashMap::new();
        for (i, function) in functions.iter().enumerate().skip(1) {
            function_names.entry(function.name.clone()).or_insert(i);
        }
        Ok(Self {
            interface,
            global_defs: defs(global_defs, &strings, globals.len())?,
            field_defs: defs(field_defs, &strings, entity_size)?,
            function_names,
            functions,
            statements,
            globals,
            strings,
            entity_size,
        })
    }

    pub fn global(&self, name: &str) -> Option<Def> {
        self.global_defs.get(name).copied()
    }

    pub fn field(&self, name: &str) -> Option<Def> {
        self.field_defs.get(name).copied()
    }

    /// Function number, as stored in function variables.
    pub fn function(&self, name: &str) -> Option<usize> {
        self.function_names.get(name).copied()
    }
}
