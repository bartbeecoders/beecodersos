//! A WebAssembly interpreter: the sandbox that apps run in (roadmap phase 9).
//!
//! A `.wasm` file is a program for a small virtual machine. It can compute,
//! and use its own block of memory; everything else (printing, reading a
//! line, the time) it must ask for through imported functions, which the
//! caller answers in [`Host::call`]. So a program can do exactly what the
//! host lets it do, and a broken or hostile one can end in a [`Trap`] but
//! never touch anything outside its memory.
//!
//! What is understood: WebAssembly 1.0 with the additions today's compilers
//! use by default (sign extension, saturating float-to-integer conversions,
//! `memory.copy` / `memory.fill` / `memory.init`, blocks with several
//! results). Not: SIMD, threads, reference types beyond the one function
//! table, imported memories, tables or globals.
//!
//! The file is untrusted. [`Module::parse`] checks every length and index it
//! can; the interpreter checks the rest while it runs (it does not verify the
//! types on the stack beforehand, so a malformed program computes nonsense or
//! traps, with every access still bounds-checked). Memory, stack depth and
//! running time are limited by the caller ([`Limits`], [`Host::tick`]).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

/// Bytes in one page of WebAssembly memory.
pub const PAGE: usize = 65536;

/// Why a program stopped, other than by finishing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trap {
    /// The file is not a WebAssembly program this interpreter can run.
    Malformed(&'static str),
    /// The program ran into an `unreachable` instruction (a panic, usually).
    Unreachable,
    /// Calls nested too deep, or too many values on the stack.
    StackOverflow,
    /// A read or write outside the program's memory.
    OutOfBounds,
    DivideByZero,
    /// An integer result that does not fit (`MIN / -1`, a float too large).
    IntegerOverflow,
    /// A float that is not a number, converted to an integer.
    BadConversion,
    /// An indirect call through an empty or wrong table entry.
    BadCall,
    /// It needs more memory than the limit allows at the start.
    TooBig,
    /// [`Host::tick`] said stop (Ctrl+C, or out of time).
    Stopped,
    /// The program asked to end with this code.
    Exit(i32),
    /// The host refused or failed a call.
    Host(&'static str),
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Trap::Malformed(why) => write!(f, "not a program this OS can run ({why})"),
            Trap::Unreachable => f.write_str("the program gave up (unreachable)"),
            Trap::StackOverflow => f.write_str("calls nested too deep"),
            Trap::OutOfBounds => f.write_str("it reached outside its memory"),
            Trap::DivideByZero => f.write_str("division by zero"),
            Trap::IntegerOverflow => f.write_str("a number too large for an integer"),
            Trap::BadConversion => f.write_str("not-a-number converted to an integer"),
            Trap::BadCall => f.write_str("a call to a function that is not there"),
            Trap::TooBig => f.write_str("it needs more memory than an app may have"),
            Trap::Stopped => f.write_str("stopped"),
            Trap::Exit(code) => write!(f, "ended with code {code}"),
            Trap::Host(why) => f.write_str(why),
        }
    }
}

const fn bad(why: &'static str) -> Trap {
    Trap::Malformed(why)
}

/// What the program may use.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Most memory, in pages of 64 KiB (`memory.grow` beyond it fails).
    pub pages: u32,
    /// Most values on the stack (8 bytes each).
    pub stack: usize,
    /// Deepest nesting of calls.
    pub calls: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { pages: 256, stack: 1 << 17, calls: 2048 }
    }
}

/// The outside world, as the program sees it.
pub trait Host {
    /// The program called the imported function `module.name`. `memory` is
    /// the program's memory: pointers in `args` are offsets into it and must
    /// be checked. The answer is the function's result, if it has one.
    fn call(&mut self, module: &str, name: &str, args: &[u64], memory: &mut [u8]) -> Result<Option<u64>, Trap>;
    /// Called every [`TICK`] instructions; `false` stops the program.
    fn tick(&mut self) -> bool {
        true
    }
}

/// Instructions between two calls of [`Host::tick`].
pub const TICK: u32 = 16384;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct FuncType {
    params: Vec<u8>,
    results: Vec<u8>,
}

/// A function the program wants from the host.
#[derive(Debug, Clone)]
pub struct Import {
    pub module: String,
    pub name: String,
    ty: u32,
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Unreachable,
    Nop,
    Block { end: u32, params: u16, results: u16 },
    Loop { params: u16 },
    If { else_: u32, end: u32, params: u16, results: u16 },
    Else { end: u32 },
    End,
    Br(u32),
    BrIf(u32),
    /// `len` targets and then the default one, in `Module::br_tables`.
    BrTable { start: u32, len: u32 },
    Return,
    Call(u32),
    CallIndirect(u32),
    Drop,
    Select,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    Load { op: u8, offset: u32 },
    Store { op: u8, offset: u32 },
    MemorySize,
    MemoryGrow,
    Const(u64),
    /// 0x45..=0xC4: comparisons, arithmetic and conversions.
    Num(u8),
    TruncSat(u8),
    MemoryCopy,
    MemoryFill,
    MemoryInit(u32),
    DataDrop(u32),
}

#[derive(Debug, Clone)]
struct Func {
    ty: u32,
    /// Local variables besides the parameters.
    locals: u32,
    code: Vec<Op>,
}

#[derive(Debug, Clone)]
struct Data {
    /// Where it goes at the start; `None`: only on `memory.init`.
    offset: Option<u32>,
    bytes: Vec<u8>,
}

/// A parsed program: load it once, run it with [`Instance`].
#[derive(Debug, Clone, Default)]
pub struct Module {
    types: Vec<FuncType>,
    imports: Vec<Import>,
    funcs: Vec<Func>,
    table: Option<u32>,
    elements: Vec<(u32, Vec<u32>)>,
    memory: Option<(u32, Option<u32>)>,
    globals: Vec<u64>,
    exports: Vec<(String, u8, u32)>,
    start: Option<u32>,
    data: Vec<Data>,
    br_tables: Vec<u32>,
}

/// Most local variables in one function, and most entries in the table.
const MAX_LOCALS: u32 = 50_000;
const MAX_TABLE: u32 = 100_000;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0 }
    }
    fn left(&self) -> usize {
        self.data.len() - self.pos
    }
    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }
    fn byte(&mut self) -> Result<u8, Trap> {
        let b = *self.data.get(self.pos).ok_or(bad("the file ends early"))?;
        self.pos += 1;
        Ok(b)
    }
    fn peek(&self) -> Result<u8, Trap> {
        self.data.get(self.pos).copied().ok_or(bad("the file ends early"))
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Trap> {
        if n > self.left() {
            return Err(bad("the file ends early"));
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }
    /// An unsigned LEB128 number of at most `bits` bits.
    fn unsigned(&mut self, bits: u32) -> Result<u64, Trap> {
        let mut value = 0u64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift >= bits {
                return Err(bad("a number is too long"));
            }
            value |= ((b & 0x7F) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        if bits < 64 && value >> bits != 0 {
            return Err(bad("a number is too large"));
        }
        Ok(value)
    }
    /// A signed LEB128 number.
    fn signed(&mut self, bits: u32) -> Result<i64, Trap> {
        let mut value = 0i64;
        let mut shift = 0;
        loop {
            let b = self.byte()?;
            if shift >= bits {
                return Err(bad("a number is too long"));
            }
            value |= ((b & 0x7F) as i64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && b & 0x40 != 0 {
                    value |= -1i64 << shift;
                }
                break;
            }
        }
        Ok(value)
    }
    fn u32(&mut self) -> Result<u32, Trap> {
        Ok(self.unsigned(32)? as u32)
    }
    /// The length of a list: every entry takes at least one byte, so a
    /// count beyond what is left in the file is a lie.
    fn count(&mut self) -> Result<usize, Trap> {
        let n = self.u32()? as usize;
        if n > self.left() {
            return Err(bad("a list is longer than the file"));
        }
        Ok(n)
    }
    fn name(&mut self) -> Result<String, Trap> {
        let n = self.count()?;
        let bytes = self.bytes(n)?;
        core::str::from_utf8(bytes).map(String::from).map_err(|_| bad("a name is not text"))
    }
    fn limits(&mut self) -> Result<(u32, Option<u32>), Trap> {
        match self.byte()? {
            0 => Ok((self.u32()?, None)),
            1 => {
                let min = self.u32()?;
                Ok((min, Some(self.u32()?)))
            }
            _ => Err(bad("shared or 64-bit memory")),
        }
    }
    /// A constant expression: one `const` instruction and `end`.
    fn constant(&mut self) -> Result<u64, Trap> {
        let value = match self.byte()? {
            0x41 => self.signed(32)? as u32 as u64,
            0x42 => self.signed(64)? as u64,
            0x43 => u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()) as u64,
            0x44 => u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()),
            _ => return Err(bad("a start value that is not a constant")),
        };
        if self.byte()? != 0x0B {
            return Err(bad("a start value that is not a constant"));
        }
        Ok(value)
    }
}

fn is_value_type(b: u8) -> bool {
    matches!(b, 0x7F | 0x7E | 0x7D | 0x7C | 0x7B | 0x70 | 0x6F)
}

impl Module {
    /// Reads a `.wasm` file.
    pub fn parse(file: &[u8]) -> Result<Module, Trap> {
        let mut r = Reader::new(file);
        if r.bytes(4).ok() != Some(b"\0asm") {
            return Err(bad("no WebAssembly header"));
        }
        if r.bytes(4)? != [1, 0, 0, 0] {
            return Err(bad("an unknown WebAssembly version"));
        }
        let mut m = Module::default();
        let mut declared: Vec<u32> = Vec::new();
        let mut code_seen = false;
        while !r.done() {
            let id = r.byte()?;
            let size = r.count()?;
            let mut s = Reader::new(r.bytes(size)?);
            match id {
                1 => {
                    for _ in 0..s.count()? {
                        if s.byte()? != 0x60 {
                            return Err(bad("a type that is not a function"));
                        }
                        let mut ty = FuncType::default();
                        for _ in 0..s.count()? {
                            ty.params.push(s.byte()?);
                        }
                        for _ in 0..s.count()? {
                            ty.results.push(s.byte()?);
                        }
                        if ty.params.len() > 1000 || ty.results.len() > 1000 {
                            return Err(bad("a function with too many parameters"));
                        }
                        m.types.push(ty);
                    }
                }
                2 => {
                    for _ in 0..s.count()? {
                        let module = s.name()?;
                        let name = s.name()?;
                        if s.byte()? != 0 {
                            return Err(bad("it imports something other than a function"));
                        }
                        let ty = s.u32()?;
                        if m.types.get(ty as usize).ok_or(bad("an unknown type"))?.results.len() > 1 {
                            return Err(bad("an imported function with several results"));
                        }
                        m.imports.push(Import { module, name, ty });
                    }
                }
                3 => {
                    for _ in 0..s.count()? {
                        let ty = s.u32()?;
                        if ty as usize >= m.types.len() {
                            return Err(bad("an unknown type"));
                        }
                        declared.push(ty);
                    }
                }
                4 => {
                    let n = s.count()?;
                    if n > 1 {
                        return Err(bad("more than one table"));
                    }
                    if n == 1 {
                        if s.byte()? != 0x70 {
                            return Err(bad("a table of something other than functions"));
                        }
                        let (min, _) = s.limits()?;
                        if min > MAX_TABLE {
                            return Err(bad("a table that is too large"));
                        }
                        m.table = Some(min);
                    }
                }
                5 => {
                    let n = s.count()?;
                    if n > 1 {
                        return Err(bad("more than one memory"));
                    }
                    if n == 1 {
                        m.memory = Some(s.limits()?);
                    }
                }
                6 => {
                    for _ in 0..s.count()? {
                        if !is_value_type(s.byte()?) {
                            return Err(bad("a variable of an unknown type"));
                        }
                        s.byte()?;
                        m.globals.push(s.constant()?);
                    }
                }
                7 => {
                    for _ in 0..s.count()? {
                        let name = s.name()?;
                        let kind = s.byte()?;
                        m.exports.push((name, kind, s.u32()?));
                    }
                }
                8 => m.start = Some(s.u32()?),
                9 => {
                    for _ in 0..s.count()? {
                        let flags = s.u32()?;
                        if flags > 3 {
                            return Err(bad("a table filled with expressions"));
                        }
                        if flags == 2 && s.u32()? != 0 {
                            return Err(bad("more than one table"));
                        }
                        let offset = if flags & 1 == 0 { Some(s.constant()? as u32) } else { None };
                        if flags != 0 && s.byte()? != 0 {
                            return Err(bad("a table of something other than functions"));
                        }
                        let mut funcs = Vec::new();
                        for _ in 0..s.count()? {
                            funcs.push(s.u32()?);
                        }
                        if let Some(offset) = offset {
                            m.elements.push((offset, funcs));
                        }
                    }
                }
                10 => {
                    if code_seen || s.count()? != declared.len() {
                        return Err(bad("the functions and their code do not match"));
                    }
                    code_seen = true;
                    for &ty in &declared {
                        let size = s.count()?;
                        let mut body = Reader::new(s.bytes(size)?);
                        let func = m.compile(ty, &mut body, declared.len())?;
                        m.funcs.push(func);
                    }
                }
                11 => {
                    for _ in 0..s.count()? {
                        let flags = s.u32()?;
                        if flags > 2 || (flags == 2 && s.u32()? != 0) {
                            return Err(bad("more than one memory"));
                        }
                        let offset = if flags != 1 { Some(s.constant()? as u32) } else { None };
                        let n = s.count()?;
                        m.data.push(Data { offset, bytes: s.bytes(n)?.to_vec() });
                    }
                }
                0 | 12 => {} // names and other notes; the number of data segments
                _ => return Err(bad("an unknown section")),
            }
            if id != 0 && id != 12 && !s.done() {
                return Err(bad("a section is longer than what is in it"));
            }
        }
        if !code_seen && !declared.is_empty() {
            return Err(bad("the functions and their code do not match"));
        }
        let funcs = (m.imports.len() + m.funcs.len()) as u32;
        let known = |f: &u32| *f < funcs;
        if !m.start.iter().all(known)
            || !m.exports.iter().all(|(_, kind, index)| *kind != 0 || known(index))
            || !m.elements.iter().all(|(_, list)| list.iter().all(known))
        {
            return Err(bad("an unknown function"));
        }
        Ok(m)
    }

    /// The functions it wants from the host.
    pub fn imports(&self) -> &[Import] {
        &self.imports
    }

    /// The number of the exported function `name`.
    pub fn export(&self, name: &str) -> Option<u32> {
        self.exports.iter().find(|(n, kind, _)| *kind == 0 && n == name).map(|(_, _, index)| *index)
    }

    /// How many parameters and results function `index` has.
    pub fn signature(&self, index: u32) -> Option<(usize, usize)> {
        let ty = self.type_of(index)?;
        Some((ty.params.len(), ty.results.len()))
    }

    fn type_of(&self, index: u32) -> Option<&FuncType> {
        let index = index as usize;
        let ty = match self.imports.get(index) {
            Some(import) => import.ty,
            None => self.funcs.get(index - self.imports.len())?.ty,
        };
        self.types.get(ty as usize)
    }

    /// (parameters, results) of a block.
    fn block_type(&self, r: &mut Reader) -> Result<(u16, u16), Trap> {
        let b = r.peek()?;
        if b == 0x40 || is_value_type(b) {
            r.byte()?;
            return Ok((0, if b == 0x40 { 0 } else { 1 }));
        }
        let index = r.signed(33)?;
        let ty = usize::try_from(index).ok().and_then(|i| self.types.get(i)).ok_or(bad("an unknown type"))?;
        Ok((ty.params.len() as u16, ty.results.len() as u16))
    }

    /// Turns a function's bytes into instructions with every jump worked out.
    fn compile(&mut self, ty: u32, r: &mut Reader, declared: usize) -> Result<Func, Trap> {
        let params = self.types[ty as usize].params.len() as u32;
        let mut locals = 0u32;
        for _ in 0..r.count()? {
            let n = r.u32()?;
            if !is_value_type(r.byte()?) {
                return Err(bad("a variable of an unknown type"));
            }
            locals = locals.checked_add(n).filter(|&total| total <= MAX_LOCALS).ok_or(bad("too many variables in a function"))?;
        }
        let variables = params + locals;
        let funcs = (self.imports.len() + declared) as u32;
        // (Asked for politely: a huge function must not use up the kernel's memory.)
        let mut code: Vec<Op> = Vec::new();
        code.try_reserve_exact(r.left()).map_err(|_| bad("a function too large for this machine"))?;
        // The blocks we are inside of: the index of their first instruction.
        let mut open: Vec<usize> = Vec::new();
        loop {
            let at = code.len();
            let op = match r.byte()? {
                0x00 => Op::Unreachable,
                0x01 => Op::Nop,
                0x02 => {
                    let (params, results) = self.block_type(r)?;
                    open.push(at);
                    Op::Block { end: 0, params, results }
                }
                0x03 => {
                    let (params, _) = self.block_type(r)?;
                    open.push(at);
                    Op::Loop { params }
                }
                0x04 => {
                    let (params, results) = self.block_type(r)?;
                    open.push(at);
                    Op::If { else_: 0, end: 0, params, results }
                }
                0x05 => {
                    match open.last().and_then(|&start| code.get_mut(start)) {
                        Some(Op::If { else_, .. }) if *else_ == 0 => *else_ = at as u32,
                        _ => return Err(bad("an else without an if")),
                    }
                    Op::Else { end: 0 }
                }
                0x0B => {
                    let Some(start) = open.pop() else {
                        code.push(Op::End);
                        break;
                    };
                    let here = at as u32;
                    match &mut code[start] {
                        Op::Block { end, .. } => *end = here,
                        Op::If { else_, end, .. } => {
                            *end = here;
                            let else_ = *else_ as usize;
                            if else_ != 0 {
                                code[else_] = Op::Else { end: here };
                            }
                        }
                        _ => {}
                    }
                    Op::End
                }
                op @ (0x0C | 0x0D) => {
                    let depth = r.u32()?;
                    if depth as usize > open.len() {
                        return Err(bad("a jump out of nowhere"));
                    }
                    if op == 0x0C { Op::Br(depth) } else { Op::BrIf(depth) }
                }
                0x0E => {
                    let len = r.count()?;
                    let start = self.br_tables.len() as u32;
                    for _ in 0..=len {
                        let depth = r.u32()?;
                        if depth as usize > open.len() {
                            return Err(bad("a jump out of nowhere"));
                        }
                        self.br_tables.push(depth);
                    }
                    Op::BrTable { start, len: len as u32 }
                }
                0x0F => Op::Return,
                0x10 => {
                    let index = r.u32()?;
                    if index >= funcs {
                        return Err(bad("an unknown function"));
                    }
                    Op::Call(index)
                }
                0x11 => {
                    let ty = r.u32()?;
                    // The table's number may be written the long way (linkers leave room).
                    if ty as usize >= self.types.len() || r.u32()? != 0 {
                        return Err(bad("an unknown type"));
                    }
                    Op::CallIndirect(ty)
                }
                0x1A => Op::Drop,
                0x1B => Op::Select,
                0x1C => {
                    for _ in 0..r.count()? {
                        r.byte()?;
                    }
                    Op::Select
                }
                op @ 0x20..=0x22 => {
                    let index = r.u32()?;
                    if index >= variables {
                        return Err(bad("an unknown variable"));
                    }
                    match op {
                        0x20 => Op::LocalGet(index),
                        0x21 => Op::LocalSet(index),
                        _ => Op::LocalTee(index),
                    }
                }
                op @ (0x23 | 0x24) => {
                    let index = r.u32()?;
                    if index as usize >= self.globals.len() {
                        return Err(bad("an unknown variable"));
                    }
                    if op == 0x23 { Op::GlobalGet(index) } else { Op::GlobalSet(index) }
                }
                op @ 0x28..=0x3E => {
                    r.u32()?; // alignment: a hint
                    let offset = r.u32()?;
                    if op <= 0x35 { Op::Load { op, offset } } else { Op::Store { op, offset } }
                }
                op @ (0x3F | 0x40) => {
                    if r.byte()? != 0 {
                        return Err(bad("more than one memory"));
                    }
                    if op == 0x3F { Op::MemorySize } else { Op::MemoryGrow }
                }
                0x41 => Op::Const(r.signed(32)? as u32 as u64),
                0x42 => Op::Const(r.signed(64)? as u64),
                0x43 => Op::Const(u32::from_le_bytes(r.bytes(4)?.try_into().unwrap()) as u64),
                0x44 => Op::Const(u64::from_le_bytes(r.bytes(8)?.try_into().unwrap())),
                op @ 0x45..=0xC4 => Op::Num(op),
                0xFC => match r.u32()? {
                    kind @ 0..=7 => Op::TruncSat(kind as u8),
                    8 => {
                        let index = r.u32()?;
                        if r.byte()? != 0 {
                            return Err(bad("more than one memory"));
                        }
                        Op::MemoryInit(index)
                    }
                    9 => Op::DataDrop(r.u32()?),
                    10 => {
                        if r.bytes(2)? != [0, 0] {
                            return Err(bad("more than one memory"));
                        }
                        Op::MemoryCopy
                    }
                    11 => {
                        if r.byte()? != 0 {
                            return Err(bad("more than one memory"));
                        }
                        Op::MemoryFill
                    }
                    _ => return Err(bad("an instruction this OS does not know")),
                },
                _ => return Err(bad("an instruction this OS does not know")),
            };
            code.push(op);
        }
        if !r.done() {
            return Err(bad("a function goes on after its end"));
        }
        code.shrink_to_fit();
        Ok(Func { ty, locals, code })
    }
}

#[derive(Clone, Copy)]
struct Label {
    /// Where a jump to this label continues.
    cont: u32,
    /// The stack's height below the label's values.
    height: u32,
    /// How many values a jump takes along.
    arity: u32,
}

/// What a call returns to.
#[derive(Clone, Copy)]
struct Frame {
    func: u32,
    pc: u32,
    base: u32,
    labels: u32,
}

/// A program in memory: its variables, table and memory, ready to run.
pub struct Instance<'m> {
    module: &'m Module,
    limits: Limits,
    pub memory: Vec<u8>,
    max_pages: u32,
    globals: Vec<u64>,
    table: Vec<Option<u32>>,
    dropped: Vec<bool>,
    stack: Vec<u64>,
    labels: Vec<Label>,
    frames: Vec<Frame>,
}

fn pop(stack: &mut Vec<u64>) -> Result<u64, Trap> {
    stack.pop().ok_or(bad("the stack is empty"))
}

/// The range `[at, at + len)` of a memory of `size` bytes.
fn span(at: u64, len: u64, size: usize) -> Result<core::ops::Range<usize>, Trap> {
    let end = at.checked_add(len).filter(|&end| end <= size as u64).ok_or(Trap::OutOfBounds)?;
    Ok(at as usize..end as usize)
}

impl<'m> Instance<'m> {
    /// Sets up the program's memory, table and variables. Nothing runs yet:
    /// call [`Instance::start`] and then [`Instance::invoke`].
    pub fn new(module: &'m Module, limits: Limits) -> Result<Instance<'m>, Trap> {
        let (min, max) = module.memory.unwrap_or((0, Some(0)));
        if min > limits.pages {
            return Err(Trap::TooBig);
        }
        let mut memory = Vec::new();
        memory.try_reserve_exact(min as usize * PAGE).map_err(|_| Trap::TooBig)?;
        memory.resize(min as usize * PAGE, 0);
        for data in &module.data {
            if let Some(offset) = data.offset {
                let range = span(offset as u64, data.bytes.len() as u64, memory.len())?;
                memory[range].copy_from_slice(&data.bytes);
            }
        }
        let mut table = vec![None; module.table.unwrap_or(0) as usize];
        for (offset, funcs) in &module.elements {
            let range = span(*offset as u64, funcs.len() as u64, table.len())?;
            for (slot, func) in table[range].iter_mut().zip(funcs) {
                *slot = Some(*func);
            }
        }
        Ok(Instance {
            module,
            limits,
            memory,
            max_pages: max.unwrap_or(u32::MAX).min(limits.pages),
            globals: module.globals.clone(),
            table,
            dropped: vec![false; module.data.len()],
            stack: Vec::new(),
            labels: Vec::new(),
            frames: Vec::new(),
        })
    }

    /// Runs the program's start function, if it has one.
    pub fn start(&mut self, host: &mut dyn Host) -> Result<(), Trap> {
        match self.module.start {
            Some(start) => self.invoke(start, &[], host).map(|_| ()),
            None => Ok(()),
        }
    }

    /// Calls function `index` with `args` and gives its results.
    pub fn invoke(&mut self, index: u32, args: &[u64], host: &mut dyn Host) -> Result<Vec<u64>, Trap> {
        let module = self.module;
        let ty = module.type_of(index).ok_or(bad("an unknown function"))?;
        if args.len() != ty.params.len() {
            return Err(bad("the wrong number of arguments"));
        }
        self.stack.clear();
        self.labels.clear();
        self.frames.clear();
        if let Some(import) = module.imports.get(index as usize) {
            let result = host.call(&import.module, &import.name, args, &mut self.memory)?;
            return Ok(result.into_iter().take(ty.results.len()).collect());
        }
        self.stack.extend_from_slice(args);
        let result = self.run(index, host);
        let out = match result {
            Ok(()) if self.stack.len() == ty.results.len() => Ok(self.stack.clone()),
            Ok(()) => Err(bad("the wrong number of results")),
            Err(trap) => Err(trap),
        };
        self.stack.clear();
        self.labels.clear();
        self.frames.clear();
        out
    }

    /// The interpreter: `entry`'s arguments are on the stack, its results
    /// are there afterwards.
    fn run(&mut self, entry: u32, host: &mut dyn Host) -> Result<(), Trap> {
        let Instance { module, limits, memory, max_pages, globals, table, dropped, stack, labels, frames } = self;
        let module: &Module = module;
        let imports = module.imports.len();

        // The function being run, and where its variables and labels start.
        let mut func = entry as usize - imports;
        let mut f = &module.funcs[func];
        let mut code: &[Op] = &f.code;
        let mut pc = 0usize;
        let mut base = 0usize;
        let mut label_base = 0usize;
        stack.resize(stack.len() + f.locals as usize, 0);
        let mut fuel = TICK;

        // Leaves the current function: its results move down to where its
        // arguments were. `break`s out of the main loop after the last one.
        macro_rules! leave {
            ($main:lifetime) => {{
                let n = module.types[f.ty as usize].results.len();
                let from = stack.len().checked_sub(n).filter(|&from| from >= base).ok_or(bad("the stack is empty"))?;
                stack.copy_within(from.., base);
                stack.truncate(base + n);
                labels.truncate(label_base);
                let Some(frame) = frames.pop() else { break $main };
                func = frame.func as usize;
                f = &module.funcs[func];
                code = &f.code;
                pc = frame.pc as usize;
                base = frame.base as usize;
                label_base = frame.labels as usize;
            }};
        }
        macro_rules! jump {
            ($main:lifetime, $depth:expr) => {{
                let depth = $depth as usize;
                let inside = labels.len() - label_base;
                if depth > inside {
                    return Err(bad("a jump out of nowhere"));
                }
                if depth == inside {
                    leave!($main);
                } else {
                    let index = labels.len() - 1 - depth;
                    let label = labels[index];
                    let (height, n) = (label.height as usize, label.arity as usize);
                    let from = stack.len().checked_sub(n).filter(|&from| from >= height).ok_or(bad("the stack is empty"))?;
                    stack.copy_within(from.., height);
                    stack.truncate(height + n);
                    labels.truncate(index);
                    pc = label.cont as usize;
                }
            }};
        }
        macro_rules! enter {
            ($cont:expr, $params:expr, $arity:expr) => {{
                let height = stack.len().checked_sub($params as usize).ok_or(bad("the stack is empty"))?;
                if labels.len() >= limits.stack {
                    return Err(Trap::StackOverflow);
                }
                labels.push(Label { cont: $cont as u32, height: height as u32, arity: $arity as u32 });
            }};
        }
        macro_rules! call {
            ($index:expr) => {{
                let index = $index as usize;
                if let Some(import) = module.imports.get(index) {
                    let ty = &module.types[import.ty as usize];
                    let from = stack.len().checked_sub(ty.params.len()).ok_or(bad("the stack is empty"))?;
                    let result = host.call(&import.module, &import.name, &stack[from..], memory)?;
                    stack.truncate(from);
                    if !ty.results.is_empty() {
                        stack.push(result.unwrap_or(0));
                    }
                } else {
                    let callee = module.funcs.get(index - imports).ok_or(bad("an unknown function"))?;
                    let params = module.types[callee.ty as usize].params.len();
                    let new_base = stack.len().checked_sub(params).ok_or(bad("the stack is empty"))?;
                    if frames.len() >= limits.calls || stack.len() + callee.locals as usize > limits.stack {
                        return Err(Trap::StackOverflow);
                    }
                    frames.push(Frame { func: func as u32, pc: pc as u32, base: base as u32, labels: label_base as u32 });
                    func = index - imports;
                    f = callee;
                    code = &f.code;
                    pc = 0;
                    base = new_base;
                    label_base = labels.len();
                    stack.resize(stack.len() + f.locals as usize, 0);
                }
            }};
        }

        'main: loop {
            fuel -= 1;
            if fuel == 0 {
                fuel = TICK;
                if stack.len() > limits.stack {
                    return Err(Trap::StackOverflow);
                }
                if !host.tick() {
                    return Err(Trap::Stopped);
                }
            }
            let op = *code.get(pc).ok_or(bad("a function without an end"))?;
            pc += 1;
            match op {
                Op::Unreachable => return Err(Trap::Unreachable),
                Op::Nop => {}
                Op::Block { end, params, results } => enter!(end + 1, params, results),
                Op::Loop { params } => enter!(pc - 1, params, params),
                Op::If { else_, end, params, results } => {
                    let condition = pop(stack)? as u32;
                    enter!(end + 1, params, results);
                    if condition == 0 {
                        // To the `else` branch, or to the `end` (which drops the label).
                        pc = if else_ != 0 { else_ as usize + 1 } else { end as usize };
                    }
                }
                Op::Else { end } => pc = end as usize,
                Op::End => {
                    if labels.len() == label_base {
                        leave!('main);
                    } else {
                        labels.pop();
                    }
                }
                Op::Br(depth) => jump!('main, depth),
                Op::BrIf(depth) => {
                    if pop(stack)? as u32 != 0 {
                        jump!('main, depth);
                    }
                }
                Op::BrTable { start, len } => {
                    let choice = (pop(stack)? as u32).min(len);
                    let depth = *module.br_tables.get((start + choice) as usize).ok_or(bad("a jump out of nowhere"))?;
                    jump!('main, depth);
                }
                Op::Return => leave!('main),
                Op::Call(index) => call!(index),
                Op::CallIndirect(ty) => {
                    let slot = pop(stack)? as u32;
                    let index = table.get(slot as usize).copied().flatten().ok_or(Trap::BadCall)?;
                    let wanted = module.types.get(ty as usize).ok_or(bad("an unknown type"))?;
                    if module.type_of(index) != Some(wanted) {
                        return Err(Trap::BadCall);
                    }
                    call!(index);
                }
                Op::Drop => {
                    pop(stack)?;
                }
                Op::Select => {
                    let condition = pop(stack)? as u32;
                    let b = pop(stack)?;
                    let a = pop(stack)?;
                    stack.push(if condition != 0 { a } else { b });
                }
                Op::LocalGet(index) => {
                    let value = *stack.get(base + index as usize).ok_or(bad("the stack is empty"))?;
                    stack.push(value);
                }
                Op::LocalSet(index) => {
                    let value = pop(stack)?;
                    *stack.get_mut(base + index as usize).ok_or(bad("the stack is empty"))? = value;
                }
                Op::LocalTee(index) => {
                    let value = *stack.last().ok_or(bad("the stack is empty"))?;
                    *stack.get_mut(base + index as usize).ok_or(bad("the stack is empty"))? = value;
                }
                Op::GlobalGet(index) => stack.push(*globals.get(index as usize).ok_or(bad("an unknown variable"))?),
                Op::GlobalSet(index) => {
                    let value = pop(stack)?;
                    *globals.get_mut(index as usize).ok_or(bad("an unknown variable"))? = value;
                }
                Op::Load { op, offset } => {
                    let at = (pop(stack)? as u32) as u64 + offset as u64;
                    let size = match op {
                        0x2C | 0x2D | 0x30 | 0x31 => 1,
                        0x2E | 0x2F | 0x32 | 0x33 => 2,
                        0x28 | 0x2A | 0x34 | 0x35 => 4,
                        _ => 8,
                    };
                    let mut raw = [0u8; 8];
                    raw[..size].copy_from_slice(&memory[span(at, size as u64, memory.len())?]);
                    let v = u64::from_le_bytes(raw);
                    stack.push(match op {
                        0x2C => v as u8 as i8 as i32 as u32 as u64,
                        0x2E => v as u16 as i16 as i32 as u32 as u64,
                        0x30 => v as u8 as i8 as i64 as u64,
                        0x32 => v as u16 as i16 as i64 as u64,
                        0x34 => v as u32 as i32 as i64 as u64,
                        _ => v,
                    });
                }
                Op::Store { op, offset } => {
                    let value = pop(stack)?;
                    let at = (pop(stack)? as u32) as u64 + offset as u64;
                    let size = match op {
                        0x3A | 0x3C => 1,
                        0x3B | 0x3D => 2,
                        0x36 | 0x38 | 0x3E => 4,
                        _ => 8,
                    };
                    let range = span(at, size as u64, memory.len())?;
                    memory[range].copy_from_slice(&value.to_le_bytes()[..size]);
                }
                Op::MemorySize => stack.push((memory.len() / PAGE) as u64),
                Op::MemoryGrow => {
                    let more = pop(stack)? as u32;
                    let pages = (memory.len() / PAGE) as u32;
                    match pages.checked_add(more).filter(|&total| total <= *max_pages) {
                        // "No" also when the machine itself has no room left.
                        Some(total) if memory.try_reserve_exact(more as usize * PAGE).is_ok() => {
                            memory.resize(total as usize * PAGE, 0);
                            stack.push(pages as u64);
                        }
                        Some(_) => stack.push(u32::MAX as u64),
                        None => stack.push(u32::MAX as u64),
                    }
                }
                Op::Const(value) => stack.push(value),
                Op::Num(op) => numeric(op, stack)?,
                Op::TruncSat(kind) => {
                    let v = pop(stack)?;
                    let (single, double) = (f32::from_bits(v as u32), f64::from_bits(v));
                    stack.push(match kind {
                        0 => single as i32 as u32 as u64,
                        1 => single as u32 as u64,
                        2 => double as i32 as u32 as u64,
                        3 => double as u32 as u64,
                        4 => single as i64 as u64,
                        5 => single as u64,
                        6 => double as i64 as u64,
                        _ => double as u64,
                    });
                }
                Op::MemoryCopy => {
                    let n = pop(stack)? as u32 as u64;
                    let from = pop(stack)? as u32 as u64;
                    let to = pop(stack)? as u32 as u64;
                    let from = span(from, n, memory.len())?;
                    let to = span(to, n, memory.len())?;
                    memory.copy_within(from, to.start);
                }
                Op::MemoryFill => {
                    let n = pop(stack)? as u32 as u64;
                    let value = pop(stack)? as u8;
                    let to = pop(stack)? as u32 as u64;
                    let to = span(to, n, memory.len())?;
                    memory[to].fill(value);
                }
                Op::MemoryInit(index) => {
                    let n = pop(stack)? as u32 as u64;
                    let from = pop(stack)? as u32 as u64;
                    let to = pop(stack)? as u32 as u64;
                    let data = module.data.get(index as usize).ok_or(bad("unknown data"))?;
                    let bytes: &[u8] = if dropped[index as usize] { &[] } else { &data.bytes };
                    let from = span(from, n, bytes.len())?;
                    let to = span(to, n, memory.len())?;
                    memory[to].copy_from_slice(&bytes[from]);
                }
                Op::DataDrop(index) => *dropped.get_mut(index as usize).ok_or(bad("unknown data"))? = true,
            }
        }
        Ok(())
    }
}

/// The float as a whole number towards zero, if `low <= it < high`.
fn whole(x: f64, low: f64, high: f64) -> Result<f64, Trap> {
    if x.is_nan() {
        return Err(Trap::BadConversion);
    }
    let t = trunc(x);
    if t >= low && t < high { Ok(t) } else { Err(Trap::IntegerOverflow) }
}

const TWO_31: f64 = 2147483648.0;
const TWO_32: f64 = 4294967296.0;
const TWO_63: f64 = 9223372036854775808.0;
const TWO_64: f64 = 18446744073709551616.0;

/// One comparison, calculation or conversion on the stack.
fn numeric(op: u8, s: &mut Vec<u64>) -> Result<(), Trap> {
    macro_rules! i32_1 {
        (|$a:ident| $e:expr) => {{
            let $a = pop(s)? as u32;
            s.push(($e) as u32 as u64);
        }};
    }
    macro_rules! i32_2 {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = pop(s)? as u32;
            let $a = pop(s)? as u32;
            s.push(($e) as u32 as u64);
        }};
    }
    macro_rules! i64_1 {
        (|$a:ident| $e:expr) => {{
            let $a = pop(s)?;
            s.push(($e) as u64);
        }};
    }
    macro_rules! i64_2 {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = pop(s)?;
            let $a = pop(s)?;
            s.push(($e) as u64);
        }};
    }
    // Floats: `f32_*` and `f64_*` give a float, `*_cmp` a truth value.
    macro_rules! f32_1 {
        (|$a:ident| $e:expr) => {{
            let $a = f32::from_bits(pop(s)? as u32);
            let r: f32 = $e;
            s.push(r.to_bits() as u64);
        }};
    }
    macro_rules! f32_2 {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = f32::from_bits(pop(s)? as u32);
            let $a = f32::from_bits(pop(s)? as u32);
            let r: f32 = $e;
            s.push(r.to_bits() as u64);
        }};
    }
    macro_rules! f32_cmp {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = f32::from_bits(pop(s)? as u32);
            let $a = f32::from_bits(pop(s)? as u32);
            s.push(($e) as u64);
        }};
    }
    macro_rules! f64_1 {
        (|$a:ident| $e:expr) => {{
            let $a = f64::from_bits(pop(s)?);
            let r: f64 = $e;
            s.push(r.to_bits());
        }};
    }
    macro_rules! f64_2 {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = f64::from_bits(pop(s)?);
            let $a = f64::from_bits(pop(s)?);
            let r: f64 = $e;
            s.push(r.to_bits());
        }};
    }
    macro_rules! f64_cmp {
        (|$a:ident, $b:ident| $e:expr) => {{
            let $b = f64::from_bits(pop(s)?);
            let $a = f64::from_bits(pop(s)?);
            s.push(($e) as u64);
        }};
    }
    match op {
        0x45 => i32_1!(|a| a == 0),
        0x46 => i32_2!(|a, b| a == b),
        0x47 => i32_2!(|a, b| a != b),
        0x48 => i32_2!(|a, b| (a as i32) < (b as i32)),
        0x49 => i32_2!(|a, b| a < b),
        0x4A => i32_2!(|a, b| (a as i32) > (b as i32)),
        0x4B => i32_2!(|a, b| a > b),
        0x4C => i32_2!(|a, b| (a as i32) <= (b as i32)),
        0x4D => i32_2!(|a, b| a <= b),
        0x4E => i32_2!(|a, b| (a as i32) >= (b as i32)),
        0x4F => i32_2!(|a, b| a >= b),

        0x50 => i64_1!(|a| a == 0),
        0x51 => i64_2!(|a, b| a == b),
        0x52 => i64_2!(|a, b| a != b),
        0x53 => i64_2!(|a, b| (a as i64) < (b as i64)),
        0x54 => i64_2!(|a, b| a < b),
        0x55 => i64_2!(|a, b| (a as i64) > (b as i64)),
        0x56 => i64_2!(|a, b| a > b),
        0x57 => i64_2!(|a, b| (a as i64) <= (b as i64)),
        0x58 => i64_2!(|a, b| a <= b),
        0x59 => i64_2!(|a, b| (a as i64) >= (b as i64)),
        0x5A => i64_2!(|a, b| a >= b),

        0x5B => f32_cmp!(|a, b| a == b),
        0x5C => f32_cmp!(|a, b| a != b),
        0x5D => f32_cmp!(|a, b| a < b),
        0x5E => f32_cmp!(|a, b| a > b),
        0x5F => f32_cmp!(|a, b| a <= b),
        0x60 => f32_cmp!(|a, b| a >= b),
        0x61 => f64_cmp!(|a, b| a == b),
        0x62 => f64_cmp!(|a, b| a != b),
        0x63 => f64_cmp!(|a, b| a < b),
        0x64 => f64_cmp!(|a, b| a > b),
        0x65 => f64_cmp!(|a, b| a <= b),
        0x66 => f64_cmp!(|a, b| a >= b),

        0x67 => i32_1!(|a| a.leading_zeros()),
        0x68 => i32_1!(|a| a.trailing_zeros()),
        0x69 => i32_1!(|a| a.count_ones()),
        0x6A => i32_2!(|a, b| a.wrapping_add(b)),
        0x6B => i32_2!(|a, b| a.wrapping_sub(b)),
        0x6C => i32_2!(|a, b| a.wrapping_mul(b)),
        0x6D => i32_2!(|a, b| {
            if b == 0 {
                return Err(Trap::DivideByZero);
            }
            (a as i32).checked_div(b as i32).ok_or(Trap::IntegerOverflow)?
        }),
        0x6E => i32_2!(|a, b| a.checked_div(b).ok_or(Trap::DivideByZero)?),
        0x6F => i32_2!(|a, b| {
            if b == 0 {
                return Err(Trap::DivideByZero);
            }
            (a as i32).wrapping_rem(b as i32)
        }),
        0x70 => i32_2!(|a, b| a.checked_rem(b).ok_or(Trap::DivideByZero)?),
        0x71 => i32_2!(|a, b| a & b),
        0x72 => i32_2!(|a, b| a | b),
        0x73 => i32_2!(|a, b| a ^ b),
        0x74 => i32_2!(|a, b| a.wrapping_shl(b)),
        0x75 => i32_2!(|a, b| (a as i32).wrapping_shr(b)),
        0x76 => i32_2!(|a, b| a.wrapping_shr(b)),
        0x77 => i32_2!(|a, b| a.rotate_left(b & 31)),
        0x78 => i32_2!(|a, b| a.rotate_right(b & 31)),

        0x79 => i64_1!(|a| a.leading_zeros()),
        0x7A => i64_1!(|a| a.trailing_zeros()),
        0x7B => i64_1!(|a| a.count_ones()),
        0x7C => i64_2!(|a, b| a.wrapping_add(b)),
        0x7D => i64_2!(|a, b| a.wrapping_sub(b)),
        0x7E => i64_2!(|a, b| a.wrapping_mul(b)),
        0x7F => i64_2!(|a, b| {
            if b == 0 {
                return Err(Trap::DivideByZero);
            }
            (a as i64).checked_div(b as i64).ok_or(Trap::IntegerOverflow)?
        }),
        0x80 => i64_2!(|a, b| a.checked_div(b).ok_or(Trap::DivideByZero)?),
        0x81 => i64_2!(|a, b| {
            if b == 0 {
                return Err(Trap::DivideByZero);
            }
            (a as i64).wrapping_rem(b as i64)
        }),
        0x82 => i64_2!(|a, b| a.checked_rem(b).ok_or(Trap::DivideByZero)?),
        0x83 => i64_2!(|a, b| a & b),
        0x84 => i64_2!(|a, b| a | b),
        0x85 => i64_2!(|a, b| a ^ b),
        0x86 => i64_2!(|a, b| a.wrapping_shl(b as u32)),
        0x87 => i64_2!(|a, b| (a as i64).wrapping_shr(b as u32)),
        0x88 => i64_2!(|a, b| a.wrapping_shr(b as u32)),
        0x89 => i64_2!(|a, b| a.rotate_left((b & 63) as u32)),
        0x8A => i64_2!(|a, b| a.rotate_right((b & 63) as u32)),

        0x8B => f32_1!(|a| f32::from_bits(a.to_bits() & 0x7FFF_FFFF)),
        0x8C => f32_1!(|a| f32::from_bits(a.to_bits() ^ 0x8000_0000)),
        0x8D => f32_1!(|a| ceil(a as f64) as f32),
        0x8E => f32_1!(|a| floor(a as f64) as f32),
        0x8F => f32_1!(|a| trunc(a as f64) as f32),
        0x90 => f32_1!(|a| nearest(a as f64) as f32),
        0x91 => f32_1!(|a| sqrt(a as f64) as f32),
        0x92 => f32_2!(|a, b| a + b),
        0x93 => f32_2!(|a, b| a - b),
        0x94 => f32_2!(|a, b| a * b),
        0x95 => f32_2!(|a, b| a / b),
        0x96 => f32_2!(|a, b| min(a as f64, b as f64) as f32),
        0x97 => f32_2!(|a, b| max(a as f64, b as f64) as f32),
        0x98 => f32_2!(|a, b| f32::from_bits(a.to_bits() & 0x7FFF_FFFF | b.to_bits() & 0x8000_0000)),

        0x99 => f64_1!(|a| f64::from_bits(a.to_bits() & !SIGN)),
        0x9A => f64_1!(|a| f64::from_bits(a.to_bits() ^ SIGN)),
        0x9B => f64_1!(|a| ceil(a)),
        0x9C => f64_1!(|a| floor(a)),
        0x9D => f64_1!(|a| trunc(a)),
        0x9E => f64_1!(|a| nearest(a)),
        0x9F => f64_1!(|a| sqrt(a)),
        0xA0 => f64_2!(|a, b| a + b),
        0xA1 => f64_2!(|a, b| a - b),
        0xA2 => f64_2!(|a, b| a * b),
        0xA3 => f64_2!(|a, b| a / b),
        0xA4 => f64_2!(|a, b| min(a, b)),
        0xA5 => f64_2!(|a, b| max(a, b)),
        0xA6 => f64_2!(|a, b| f64::from_bits(a.to_bits() & !SIGN | b.to_bits() & SIGN)),

        0xA7 => i64_1!(|a| a as u32),
        0xA8 => i32_1!(|a| whole(f32::from_bits(a) as f64, -TWO_31, TWO_31)? as i32),
        0xA9 => i32_1!(|a| whole(f32::from_bits(a) as f64, 0.0, TWO_32)? as u32),
        0xAA => i64_1!(|a| whole(f64::from_bits(a), -TWO_31, TWO_31)? as i32 as u32),
        0xAB => i64_1!(|a| whole(f64::from_bits(a), 0.0, TWO_32)? as u32),
        0xAC => i64_1!(|a| a as u32 as i32 as i64),
        0xAD => i64_1!(|a| a as u32),
        0xAE => i64_1!(|a| whole(f32::from_bits(a as u32) as f64, -TWO_63, TWO_63)? as i64),
        0xAF => i64_1!(|a| whole(f32::from_bits(a as u32) as f64, 0.0, TWO_64)? as u64),
        0xB0 => i64_1!(|a| whole(f64::from_bits(a), -TWO_63, TWO_63)? as i64),
        0xB1 => i64_1!(|a| whole(f64::from_bits(a), 0.0, TWO_64)? as u64),

        0xB2 => i64_1!(|a| (a as u32 as i32 as f32).to_bits()),
        0xB3 => i64_1!(|a| (a as u32 as f32).to_bits()),
        0xB4 => i64_1!(|a| (a as i64 as f32).to_bits()),
        0xB5 => i64_1!(|a| (a as f32).to_bits()),
        0xB6 => i64_1!(|a| (f64::from_bits(a) as f32).to_bits()),
        0xB7 => i64_1!(|a| (a as u32 as i32 as f64).to_bits()),
        0xB8 => i64_1!(|a| (a as u32 as f64).to_bits()),
        0xB9 => i64_1!(|a| (a as i64 as f64).to_bits()),
        0xBA => i64_1!(|a| (a as f64).to_bits()),
        0xBB => i64_1!(|a| (f32::from_bits(a as u32) as f64).to_bits()),
        0xBC..=0xBF => {} // the same bits, read as the other kind

        0xC0 => i32_1!(|a| a as u8 as i8 as i32),
        0xC1 => i32_1!(|a| a as u16 as i16 as i32),
        0xC2 => i64_1!(|a| a as u8 as i8 as i64),
        0xC3 => i64_1!(|a| a as u16 as i16 as i64),
        0xC4 => i64_1!(|a| a as u32 as i32 as i64),
        _ => return Err(bad("an instruction this OS does not know")),
    }
    Ok(())
}

// Float helpers: `core` has no floor or sqrt without a math library, so
// these work on the bits. All are exact (correctly rounded).

const SIGN: u64 = 1 << 63;

/// Towards zero.
pub fn trunc(x: f64) -> f64 {
    let bits = x.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i32 - 1023;
    if exponent < 0 {
        return f64::from_bits(bits & SIGN); // below 1: zero, with its sign
    }
    if exponent >= 52 {
        return x; // whole already (or infinite, or not a number)
    }
    f64::from_bits(bits & !((1u64 << (52 - exponent)) - 1))
}

pub fn floor(x: f64) -> f64 {
    let t = trunc(x);
    if x < t { t - 1.0 } else { t }
}

pub fn ceil(x: f64) -> f64 {
    let t = trunc(x);
    // -0.5 goes up to -0, as the standard wants.
    if x > t { f64::from_bits((t + 1.0).to_bits() | (x.to_bits() & SIGN & t.to_bits())) } else { t }
}

/// To the nearest whole number, halves to the even one.
pub fn nearest(x: f64) -> f64 {
    let t = trunc(x);
    let rest = x - t;
    let rest = if rest < 0.0 { -rest } else { rest };
    let away = if x < 0.0 { t - 1.0 } else { t + 1.0 };
    let even = trunc(t / 2.0) * 2.0 == t;
    let r = if rest > 0.5 || (rest == 0.5 && !even) { away } else { t };
    // -0.4 and -0.5 give -0.
    f64::from_bits(r.to_bits() | (x.to_bits() & SIGN))
}

pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_positive() { a } else { b }
    } else if a > b {
        a
    } else {
        b
    }
}

/// The square root, rounded as the hardware would: the root of the 53-bit
/// fraction is taken as a whole number with one bit to spare for rounding.
pub fn sqrt(x: f64) -> f64 {
    let bits = x.to_bits();
    if x.is_nan() || x == 0.0 || bits == f64::INFINITY.to_bits() {
        return x;
    }
    if bits & SIGN != 0 {
        return f64::NAN;
    }
    // x = m * 2^e with m a whole number of 53 bits.
    let mut m = bits & ((1 << 52) - 1);
    let mut e = (bits >> 52) as i32;
    if e == 0 {
        // A tiny (subnormal) number: shift it up to 53 bits.
        let shift = m.leading_zeros() - 11;
        m <<= shift;
        e = 1 - shift as i32;
    } else {
        m |= 1 << 52;
    }
    e -= 1075;
    if e & 1 != 0 {
        m <<= 1;
        e -= 1;
    }
    // The root of m * 2^54 has 54 bits: 53 and one to round with.
    let square = (m as u128) << 54;
    let mut root = 0u128;
    let mut bit = 1u128 << 53;
    while bit != 0 {
        let candidate = root | bit;
        if candidate * candidate <= square {
            root = candidate;
        }
        bit >>= 1;
    }
    let exact = root * root == square;
    let mut r = (root >> 1) as u64;
    if root & 1 == 1 && (!exact || r & 1 == 1) {
        r += 1;
    }
    let mut exponent = (e - 54) / 2 + 1;
    if r == 1 << 53 {
        r >>= 1;
        exponent += 1;
    }
    f64::from_bits(((exponent + 52 + 1023) as u64) << 52 | (r & ((1 << 52) - 1)))
}

#[cfg(test)]
mod tests;
