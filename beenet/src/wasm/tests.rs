//! Tests for the WebAssembly interpreter: small programs written out byte by
//! byte, the apps the kernel carries (compiled from `apps/` by rustc), and
//! damaged files.

use super::*;
use std::string::ToString;

const I32: u8 = 0x7F;
const I64: u8 = 0x7E;
const F32: u8 = 0x7D;
const F64: u8 = 0x7C;

fn leb(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

fn sleb(mut n: i64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if (n == 0 && b & 0x40 == 0) || (n == -1 && b & 0x40 != 0) {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

fn list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = leb(items.len() as u64);
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn name(text: &str) -> Vec<u8> {
    let mut out = leb(text.len() as u64);
    out.extend_from_slice(text.as_bytes());
    out
}

/// Puts a program together, section by section.
#[derive(Default)]
struct Asm {
    types: Vec<Vec<u8>>,
    imports: Vec<Vec<u8>>,
    funcs: Vec<Vec<u8>>,
    codes: Vec<Vec<u8>>,
    table: Option<u32>,
    elements: Vec<Vec<u8>>,
    memory: Option<(u32, Option<u32>)>,
    globals: Vec<Vec<u8>>,
    exports: Vec<Vec<u8>>,
    data: Vec<Vec<u8>>,
    start: Option<u32>,
}

impl Asm {
    fn ty(&mut self, params: &[u8], results: &[u8]) -> u32 {
        let mut t = vec![0x60];
        t.extend(list(&params.iter().map(|p| vec![*p]).collect::<Vec<_>>()));
        t.extend(list(&results.iter().map(|p| vec![*p]).collect::<Vec<_>>()));
        self.types.push(t);
        self.types.len() as u32 - 1
    }
    /// An imported function `bee.NAME` (before any `func`).
    fn import(&mut self, field: &str, ty: u32) -> u32 {
        assert!(self.funcs.is_empty());
        let mut i = name("bee");
        i.extend(name(field));
        i.push(0);
        i.extend(leb(ty as u64));
        self.imports.push(i);
        self.imports.len() as u32 - 1
    }
    /// A function; `body` without its final `end`. Exported as `export`.
    fn func(&mut self, export: &str, ty: u32, locals: &[u8], body: &[u8]) -> u32 {
        let index = (self.imports.len() + self.funcs.len()) as u32;
        self.funcs.push(leb(ty as u64));
        let mut code = list(&locals.iter().map(|l| vec![1, *l]).collect::<Vec<_>>());
        code.extend_from_slice(body);
        code.push(0x0B);
        let mut entry = leb(code.len() as u64);
        entry.extend(code);
        self.codes.push(entry);
        if !export.is_empty() {
            let mut e = name(export);
            e.push(0);
            e.extend(leb(index as u64));
            self.exports.push(e);
        }
        index
    }
    fn global(&mut self, ty: u8, value: i64) {
        let mut g = vec![ty, 1, if ty == I32 { 0x41 } else { 0x42 }];
        g.extend(sleb(value));
        g.push(0x0B);
        self.globals.push(g);
    }
    fn data(&mut self, at: u32, bytes: &[u8]) {
        let mut d = vec![0, 0x41];
        d.extend(sleb(at as i64));
        d.push(0x0B);
        d.extend(leb(bytes.len() as u64));
        d.extend_from_slice(bytes);
        self.data.push(d);
    }
    fn passive(&mut self, bytes: &[u8]) {
        let mut d = vec![1];
        d.extend(leb(bytes.len() as u64));
        d.extend_from_slice(bytes);
        self.data.push(d);
    }
    fn elements(&mut self, at: u32, funcs: &[u32]) {
        let mut e = vec![0, 0x41];
        e.extend(sleb(at as i64));
        e.push(0x0B);
        e.extend(list(&funcs.iter().map(|f| leb(*f as u64)).collect::<Vec<_>>()));
        self.elements.push(e);
    }
    fn build(&self) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        let mut section = |id: u8, body: Vec<u8>| {
            out.push(id);
            out.extend(leb(body.len() as u64));
            out.extend(body);
        };
        let limits = |min: u32, max: Option<u32>| {
            let mut l = vec![max.is_some() as u8];
            l.extend(leb(min as u64));
            l.extend(max.map(|m| leb(m as u64)).unwrap_or_default());
            l
        };
        section(1, list(&self.types));
        if !self.imports.is_empty() {
            section(2, list(&self.imports));
        }
        section(3, list(&self.funcs));
        if let Some(size) = self.table {
            let mut t = vec![1, 0x70];
            t.extend(limits(size, None));
            section(4, t);
        }
        if let Some((min, max)) = self.memory {
            let mut m = vec![1];
            m.extend(limits(min, max));
            section(5, m);
        }
        if !self.globals.is_empty() {
            section(6, list(&self.globals));
        }
        section(7, list(&self.exports));
        if let Some(start) = self.start {
            section(8, leb(start as u64));
        }
        if !self.elements.is_empty() {
            section(9, list(&self.elements));
        }
        section(10, list(&self.codes));
        if !self.data.is_empty() {
            section(11, list(&self.data));
        }
        out
    }
}

/// A host that keeps what was printed, feeds lines, and counts ticks.
#[derive(Default)]
struct TestHost {
    out: String,
    lines: Vec<&'static str>,
    args: &'static str,
    ticks: u32,
    /// Stop after this many ticks (0: never).
    budget: u32,
    /// The pictures the app showed; its window "closes" after `close_after` of them.
    frames: Vec<Vec<u32>>,
    close_after: usize,
    /// The app's own files.
    files: std::collections::BTreeMap<String, Vec<u8>>,
}

fn put(memory: &mut [u8], at: u64, size: u64, text: &[u8]) -> Result<Option<u64>, Trap> {
    let n = text.len().min(size as usize);
    let range = span(at, n as u64, memory.len())?;
    memory[range].copy_from_slice(&text[..n]);
    Ok(Some(n as u64))
}

impl Host for TestHost {
    fn call(&mut self, module: &str, name: &str, args: &[u64], memory: &mut [u8]) -> Result<Option<u64>, Trap> {
        // (A damaged file may ask for anything, with any arguments.)
        let all = args;
        let args = [args.first().copied().unwrap_or(0), args.get(1).copied().unwrap_or(0)];
        match name {
            _ if module != "bee" => Err(Trap::Host("no such function")),
            "print" => {
                let range = span(args[0] as u32 as u64, args[1] as u32 as u64, memory.len())?;
                self.out.push_str(&String::from_utf8_lossy(&memory[range]));
                Ok(None)
            }
            "read_line" => {
                if self.lines.is_empty() {
                    return Ok(Some(-1i32 as u32 as u64));
                }
                let line = self.lines.remove(0);
                put(memory, args[0] as u32 as u64, args[1] as u32 as u64, line.as_bytes())
            }
            "args" => put(memory, args[0] as u32 as u64, args[1] as u32 as u64, self.args.as_bytes()),
            "time_ms" => Ok(Some(1234)),
            "exit" => Err(Trap::Exit(args[0] as i32)),
            "seven" => Ok(Some(7)),
            "show" => {
                let (width, height) = (args[1] as usize, all.get(2).copied().unwrap_or(0) as usize);
                let raw = &memory[span(args[0] as u32 as u64, (width * height * 4) as u64, memory.len())?];
                self.frames.push(raw.chunks_exact(4).map(|p| u32::from_le_bytes(p.try_into().unwrap())).collect());
                Ok(Some(0))
            }
            "key" => Ok(Some(if self.frames.len() >= self.close_after { -1i32 as u32 as u64 } else { 0 })),
            "file_read" | "file_write" | "file_remove" => {
                let file = String::from_utf8_lossy(&memory[span(args[0] as u32 as u64, args[1] as u32 as u64, memory.len())?]).into_owned();
                let (at, size) = (all.get(2).copied().unwrap_or(0) as u32 as u64, all.get(3).copied().unwrap_or(0) as u32 as u64);
                let no = Ok(Some(-1i32 as u32 as u64));
                match name {
                    "file_read" => match self.files.get(&file) {
                        Some(data) => put(memory, at, size, data).map(|_| Some(data.len() as u64)),
                        None => no,
                    },
                    "file_write" => {
                        let data = memory[span(at, size, memory.len())?].to_vec();
                        self.files.insert(file, data);
                        Ok(Some(0))
                    }
                    _ => if self.files.remove(&file).is_some() { Ok(Some(0)) } else { no },
                }
            }
            _ => Err(Trap::Host("no such function")),
        }
    }
    fn tick(&mut self) -> bool {
        self.ticks += 1;
        self.budget == 0 || self.ticks < self.budget
    }
}

fn call_with(file: &[u8], func: &str, args: &[u64], host: &mut TestHost) -> Result<Vec<u64>, Trap> {
    let module = Module::parse(file)?;
    let mut instance = Instance::new(&module, Limits::default())?;
    instance.start(host)?;
    let index = module.export(func).ok_or(Trap::Host("no such export"))?;
    instance.invoke(index, args, host)
}

fn call(file: &[u8], func: &str, args: &[u64]) -> Result<Vec<u64>, Trap> {
    call_with(file, func, args, &mut TestHost { budget: 2000, ..Default::default() })
}

/// One function `f` of this type and body, called with `args`.
fn one(params: &[u8], results: &[u8], locals: &[u8], body: &[u8], args: &[u64]) -> Result<Vec<u64>, Trap> {
    let mut asm = Asm::default();
    let ty = asm.ty(params, results);
    asm.memory = Some((1, Some(4)));
    asm.func("f", ty, locals, body);
    call(&asm.build(), "f", args)
}

#[test]
fn adds_two_numbers() {
    assert_eq!(one(&[I32, I32], &[I32], &[], &[0x20, 0, 0x20, 1, 0x6A], &[2, 40]), Ok(vec![42]));
    // 32-bit numbers wrap around.
    assert_eq!(one(&[I32, I32], &[I32], &[], &[0x20, 0, 0x20, 1, 0x6A], &[0xFFFF_FFFF, 2]), Ok(vec![1]));
}

#[test]
fn loops_and_jumps() {
    // sum of 1..=n: block { loop { if n == 0 break; acc += n; n -= 1; continue } }
    let body = [
        0x02, 0x40, 0x03, 0x40, 0x20, 0, 0x45, 0x0D, 1, 0x20, 1, 0x20, 0, 0x6A, 0x21, 1, 0x20, 0, 0x41, 1, 0x6B, 0x21, 0, 0x0C, 0, 0x0B,
        0x0B, 0x20, 1,
    ];
    assert_eq!(one(&[I32], &[I32], &[I32], &body, &[100]), Ok(vec![5050]));
    assert_eq!(one(&[I32], &[I32], &[I32], &body, &[0]), Ok(vec![0]));
    // A jump out of a block takes the block's result along and drops the rest.
    let body = [0x02, I32, 0x41, 3, 0x41, 7, 0x41, 1, 0x0D, 0, 0x1A, 0x1A, 0x41, 9, 0x0B];
    assert_eq!(one(&[], &[I32], &[], &body, &[]), Ok(vec![7]));
    // `br` at the function's own level is a return.
    assert_eq!(one(&[], &[I32], &[], &[0x41, 1, 0x41, 5, 0x0C, 0, 0x41, 9], &[]), Ok(vec![5]));
}

#[test]
fn if_and_else() {
    // if (result i32) 10 else 20
    let body = [0x20, 0, 0x04, I32, 0x41, 10, 0x05, 0x41, 20, 0x0B];
    assert_eq!(one(&[I32], &[I32], &[], &body, &[1]), Ok(vec![10]));
    assert_eq!(one(&[I32], &[I32], &[], &body, &[0]), Ok(vec![20]));
    // Without an else: the variable is only changed when the condition holds.
    let body = [0x41, 1, 0x21, 1, 0x20, 0, 0x04, 0x40, 0x41, 2, 0x21, 1, 0x0B, 0x20, 1];
    assert_eq!(one(&[I32], &[I32], &[I32], &body, &[5]), Ok(vec![2]));
    assert_eq!(one(&[I32], &[I32], &[I32], &body, &[0]), Ok(vec![1]));
    // select
    let body = [0x41, 10, 0x41, 20, 0x20, 0, 0x1B];
    assert_eq!(one(&[I32], &[I32], &[], &body, &[1]), Ok(vec![10]));
    assert_eq!(one(&[I32], &[I32], &[], &body, &[0]), Ok(vec![20]));
}

#[test]
fn jump_tables() {
    let body = [
        0x02, 0x40, 0x02, 0x40, 0x02, 0x40, 0x20, 0, 0x0E, 2, 0, 1, 2, 0x0B, 0x41, 10, 0x0F, 0x0B, 0x41, 20, 0x0F, 0x0B, 0x41, 30,
    ];
    for (n, expected) in [(0, 10), (1, 20), (2, 30), (99, 30), (0xFFFF_FFFF, 30)] {
        assert_eq!(one(&[I32], &[I32], &[], &body, &[n]), Ok(vec![expected]));
    }
}

#[test]
fn blocks_with_parameters_and_several_results() {
    let mut asm = Asm::default();
    let f = asm.ty(&[], &[I32]);
    let unary = asm.ty(&[I32], &[I32]);
    let pair = asm.ty(&[], &[I32, I32]);
    // 5, then a block that takes it and adds 1.
    asm.func("block", f, &[], &[0x41, 5, 0x02, unary as u8, 0x41, 1, 0x6A, 0x0B]);
    // A loop with a parameter: doubles until above 100.
    asm.func("loop", f, &[I32], &[0x41, 3, 0x03, unary as u8, 0x41, 2, 0x6C, 0x22, 0, 0x20, 0, 0x41, 0xE4, 0, 0x48, 0x0D, 0, 0x0B]);
    // The table's number in a call, written the long way as linkers do.
    asm.table = Some(1);
    asm.func("long_form", f, &[], &[0x41, 0, 0x11, f as u8, 0x80, 0x80, 0x80, 0x80, 0x00]);
    let two = asm.func("two", pair, &[], &[0x41, 30, 0x41, 12]);
    asm.func("sum", f, &[], &[0x10, two as u8, 0x6A]);
    let file = asm.build();
    assert_eq!(call(&file, "block", &[]), Ok(vec![6]));
    assert_eq!(call(&file, "two", &[]), Ok(vec![30, 12]));
    assert_eq!(call(&file, "sum", &[]), Ok(vec![42]));
    assert_eq!(call(&file, "loop", &[]), Ok(vec![192]));
    assert_eq!(call(&file, "long_form", &[]), Err(Trap::BadCall));
}

#[test]
fn calls_itself() {
    let mut asm = Asm::default();
    let ty = asm.ty(&[I64], &[I64]);
    // n == 0 ? 1 : n * fact(n - 1)
    asm.func("fact", ty, &[], &[0x20, 0, 0x50, 0x04, I64, 0x42, 1, 0x05, 0x20, 0, 0x20, 0, 0x42, 1, 0x7D, 0x10, 0, 0x7E, 0x0B]);
    // Never ends: calls itself for ever.
    asm.func("deep", ty, &[], &[0x20, 0, 0x10, 1]);
    let file = asm.build();
    assert_eq!(call(&file, "fact", &[20]), Ok(vec![2432902008176640000]));
    assert_eq!(call(&file, "deep", &[1]), Err(Trap::StackOverflow));
}

#[test]
fn memory_and_data() {
    let mut asm = Asm::default();
    let get = asm.ty(&[I32], &[I32]);
    let get64 = asm.ty(&[I32], &[I64]);
    let set = asm.ty(&[I32, I32], &[]);
    asm.memory = Some((1, None));
    asm.data(16, b"bee\xFF\xFE\xFD\xFC\x80");
    asm.func("byte", get, &[], &[0x20, 0, 0x2D, 0, 0]);
    asm.func("signed_byte", get, &[], &[0x20, 0, 0x2C, 0, 0]);
    asm.func("word", get, &[], &[0x20, 0, 0x28, 2, 0]);
    asm.func("word_plus_4", get, &[], &[0x20, 0, 0x28, 2, 4]);
    asm.func("far", get, &[], &[0x20, 0, 0x28, 2, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
    asm.func("signed_16_as_64", get64, &[], &[0x20, 0, 0x32, 1, 0]);
    asm.func("signed_32_as_64", get64, &[], &[0x20, 0, 0x34, 2, 0]);
    asm.func("long", get64, &[], &[0x20, 0, 0x29, 3, 0]);
    asm.func("store", set, &[], &[0x20, 0, 0x20, 1, 0x36, 2, 0]);
    asm.func("store16", set, &[], &[0x20, 0, 0x20, 1, 0x3B, 1, 0]);
    let file = asm.build();
    assert_eq!(call(&file, "byte", &[17]), Ok(vec![b'e' as u64]));
    assert_eq!(call(&file, "byte", &[19]), Ok(vec![0xFF]));
    assert_eq!(call(&file, "signed_byte", &[19]), Ok(vec![0xFFFF_FFFF]));
    assert_eq!(call(&file, "word", &[16]), Ok(vec![0xFF656562]));
    assert_eq!(call(&file, "word_plus_4", &[16]), Ok(vec![0x80FCFDFE]));
    assert_eq!(call(&file, "signed_16_as_64", &[19]), Ok(vec![0xFFFF_FFFF_FFFF_FEFF]));
    assert_eq!(call(&file, "signed_32_as_64", &[20]), Ok(vec![0xFFFF_FFFF_80FC_FDFE]));
    assert_eq!(call(&file, "long", &[16]), Ok(vec![0x80FCFDFE_FF656562]));
    // The last four bytes can be read, one further cannot.
    assert_eq!(call(&file, "word", &[65532]), Ok(vec![0]));
    assert_eq!(call(&file, "word", &[65533]), Err(Trap::OutOfBounds));
    assert_eq!(call(&file, "word", &[0xFFFF_FFFF]), Err(Trap::OutOfBounds));
    assert_eq!(call(&file, "far", &[0xFFFF_FFFF]), Err(Trap::OutOfBounds));
    assert_eq!(call(&file, "long", &[65529]), Err(Trap::OutOfBounds));
    assert_eq!(call(&file, "store", &[65533, 1]), Err(Trap::OutOfBounds));

    // What is stored is read back, by the same instance.
    let module = Module::parse(&file).unwrap();
    let mut instance = Instance::new(&module, Limits::default()).unwrap();
    let mut host = TestHost::default();
    instance.invoke(module.export("store").unwrap(), &[200, 0x12345678], &mut host).unwrap();
    instance.invoke(module.export("store16").unwrap(), &[202, 0xABCD], &mut host).unwrap();
    assert_eq!(instance.invoke(module.export("word").unwrap(), &[200], &mut host), Ok(vec![0xABCD5678]));
    assert_eq!(&instance.memory[200..204], &[0x78, 0x56, 0xCD, 0xAB]);

    // Data that does not fit in the memory: no instance.
    let mut asm = Asm::default();
    asm.memory = Some((1, None));
    asm.data(65534, b"bee");
    assert_eq!(Instance::new(&Module::parse(&asm.build()).unwrap(), Limits::default()).err(), Some(Trap::OutOfBounds));
}

#[test]
fn memory_grows_up_to_the_limit() {
    let mut asm = Asm::default();
    let ty = asm.ty(&[I32], &[I32]);
    let none = asm.ty(&[], &[I32]);
    asm.memory = Some((1, Some(3)));
    asm.func("grow", ty, &[], &[0x20, 0, 0x40, 0]);
    asm.func("size", none, &[], &[0x3F, 0]);
    // grow by 1, then read the first word of the new page
    asm.func("use", none, &[], &[0x41, 1, 0x40, 0, 0x1A, 0x41, 0x80, 0x80, 0x04, 0x28, 2, 0]);
    let file = asm.build();
    assert_eq!(call(&file, "size", &[]), Ok(vec![1]));
    assert_eq!(call(&file, "grow", &[2]), Ok(vec![1]));
    assert_eq!(call(&file, "grow", &[3]), Ok(vec![0xFFFF_FFFF])); // its own maximum is 3 pages
    assert_eq!(call(&file, "grow", &[0xFFFF_FFFF]), Ok(vec![0xFFFF_FFFF]));
    assert_eq!(call(&file, "use", &[]), Ok(vec![0]));

    // The host's limit counts when it is lower, also at the start.
    let module = Module::parse(&file).unwrap();
    let small = Limits { pages: 2, ..Limits::default() };
    let mut instance = Instance::new(&module, small).unwrap();
    let grow = module.export("grow").unwrap();
    let mut host = TestHost::default();
    assert_eq!(instance.invoke(grow, &[2], &mut host), Ok(vec![0xFFFF_FFFF]));
    assert_eq!(instance.invoke(grow, &[1], &mut host), Ok(vec![1]));
    assert_eq!(instance.memory.len(), 2 * PAGE);
    assert_eq!(Instance::new(&module, Limits { pages: 0, ..Limits::default() }).err(), Some(Trap::TooBig));
}

#[test]
fn copy_fill_and_passive_data() {
    let mut asm = Asm::default();
    let three = asm.ty(&[I32, I32, I32], &[]);
    let none = asm.ty(&[], &[]);
    asm.memory = Some((1, None));
    asm.data(0, b"0123456789");
    asm.passive(b"honey");
    asm.func("copy", three, &[], &[0x20, 0, 0x20, 1, 0x20, 2, 0xFC, 10, 0, 0]);
    asm.func("fill", three, &[], &[0x20, 0, 0x20, 1, 0x20, 2, 0xFC, 11, 0]);
    asm.func("init", three, &[], &[0x20, 0, 0x20, 1, 0x20, 2, 0xFC, 8, 1, 0]);
    asm.func("drop", none, &[], &[0xFC, 9, 1]);
    let file = asm.build();
    let module = Module::parse(&file).unwrap();
    let mut instance = Instance::new(&module, Limits::default()).unwrap();
    let mut host = TestHost::default();
    let mut run = |instance: &mut Instance, name: &str, args: &[u64]| instance.invoke(module.export(name).unwrap(), args, &mut host);
    // Overlapping, both ways.
    run(&mut instance, "copy", &[2, 0, 6]).unwrap();
    assert_eq!(&instance.memory[..10], b"0101234589");
    run(&mut instance, "copy", &[0, 2, 6]).unwrap();
    assert_eq!(&instance.memory[..10], b"0123454589");
    run(&mut instance, "fill", &[1, b'x' as u64, 3]).unwrap();
    assert_eq!(&instance.memory[..10], b"0xxx454589");
    run(&mut instance, "init", &[20, 1, 4]).unwrap();
    assert_eq!(&instance.memory[20..25], b"oney\0");
    assert_eq!(run(&mut instance, "init", &[20, 3, 3]), Err(Trap::OutOfBounds));
    assert_eq!(run(&mut instance, "copy", &[65530, 0, 7]), Err(Trap::OutOfBounds));
    assert_eq!(run(&mut instance, "copy", &[0, 65530, 7]), Err(Trap::OutOfBounds));
    assert_eq!(run(&mut instance, "fill", &[65536, 0, 1]), Err(Trap::OutOfBounds));
    assert_eq!(run(&mut instance, "fill", &[65536, 0, 0]), Ok(vec![]));
    // After data.drop there is nothing left to copy from.
    run(&mut instance, "drop", &[]).unwrap();
    assert_eq!(run(&mut instance, "init", &[20, 0, 1]), Err(Trap::OutOfBounds));
    assert_eq!(run(&mut instance, "init", &[20, 0, 0]), Ok(vec![]));
}

#[test]
fn variables_of_the_program() {
    let mut asm = Asm::default();
    let ty = asm.ty(&[], &[I64]);
    asm.global(I64, -5);
    // counter += 3; counter
    asm.func("next", ty, &[], &[0x23, 0, 0x42, 3, 0x7C, 0x24, 0, 0x23, 0]);
    let file = asm.build();
    let module = Module::parse(&file).unwrap();
    let mut instance = Instance::new(&module, Limits::default()).unwrap();
    let next = module.export("next").unwrap();
    let mut host = TestHost::default();
    assert_eq!(instance.invoke(next, &[], &mut host), Ok(vec![-2i64 as u64]));
    assert_eq!(instance.invoke(next, &[], &mut host), Ok(vec![1]));
    // A second instance starts afresh.
    let mut other = Instance::new(&module, Limits::default()).unwrap();
    assert_eq!(other.invoke(next, &[], &mut host), Ok(vec![-2i64 as u64]));
}

#[test]
fn calls_through_the_table() {
    let mut asm = Asm::default();
    let unary = asm.ty(&[I32], &[I32]);
    let other = asm.ty(&[I64], &[I32]);
    let double = asm.func("", unary, &[], &[0x20, 0, 0x41, 2, 0x6C]);
    let negate = asm.func("", unary, &[], &[0x41, 0, 0x20, 0, 0x6B]);
    let long = asm.func("", other, &[], &[0x41, 1]);
    asm.table = Some(5);
    asm.elements(1, &[double, negate, long]);
    // f(which, x) = table[which](x)
    let pick = asm.ty(&[I32, I32], &[I32]);
    asm.func("f", pick, &[], &[0x20, 1, 0x20, 0, 0x11, unary as u8, 0]);
    let file = asm.build();
    assert_eq!(call(&file, "f", &[1, 21]), Ok(vec![42]));
    assert_eq!(call(&file, "f", &[2, 21]), Ok(vec![-21i32 as u32 as u64]));
    assert_eq!(call(&file, "f", &[0, 21]), Err(Trap::BadCall)); // empty
    assert_eq!(call(&file, "f", &[3, 21]), Err(Trap::BadCall)); // another type
    assert_eq!(call(&file, "f", &[4, 21]), Err(Trap::BadCall)); // empty
    assert_eq!(call(&file, "f", &[5, 21]), Err(Trap::BadCall)); // outside
    assert_eq!(call(&file, "f", &[0xFFFF_FFFF, 21]), Err(Trap::BadCall));
    // Entries that do not fit in the table: no instance.
    asm.elements(4, &[double, negate]);
    assert_eq!(Instance::new(&Module::parse(&asm.build()).unwrap(), Limits::default()).err(), Some(Trap::OutOfBounds));
}

#[test]
fn asks_the_host() {
    let mut asm = Asm::default();
    let print_ty = asm.ty(&[I32, I32], &[]);
    let number = asm.ty(&[], &[I32]);
    let exit_ty = asm.ty(&[I32], &[]);
    let print = asm.import("print", print_ty);
    let seven = asm.import("seven", number);
    let exit = asm.import("exit", exit_ty);
    let unknown = asm.import("format_disk", number);
    asm.memory = Some((1, None));
    asm.data(8, b"hi from the sandbox\n");
    asm.func("main", number, &[], &[0x41, 8, 0x41, 20, 0x10, print as u8, 0x10, seven as u8, 0x41, 1, 0x6A]);
    asm.func("outside", number, &[], &[0x41, 0xF0, 0xFF, 0x03, 0x41, 100, 0x10, print as u8, 0x41, 0]);
    asm.func("leave", number, &[], &[0x41, 3, 0x10, exit as u8, 0x41, 0]);
    asm.func("forbidden", number, &[], &[0x10, unknown as u8]);
    let file = asm.build();
    let mut host = TestHost::default();
    assert_eq!(call_with(&file, "main", &[], &mut host), Ok(vec![8]));
    assert_eq!(host.out, "hi from the sandbox\n");
    // A pointer outside the memory is the host's to refuse.
    assert_eq!(call(&file, "outside", &[]), Err(Trap::OutOfBounds));
    assert_eq!(call(&file, "leave", &[]), Err(Trap::Exit(3)));
    assert_eq!(call(&file, "forbidden", &[]), Err(Trap::Host("no such function")));
    let module = Module::parse(&file).unwrap();
    let names: Vec<&str> = module.imports().iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["print", "seven", "exit", "format_disk"]);
    assert_eq!(module.signature(print), Some((2, 0)));
    assert_eq!(module.signature(module.export("main").unwrap()), Some((0, 1)));
    // An imported function can be called from outside too.
    let mut instance = Instance::new(&module, Limits::default()).unwrap();
    assert_eq!(instance.invoke(seven, &[], &mut host), Ok(vec![7]));
    assert_eq!(instance.invoke(seven, &[1], &mut host), Err(Trap::Malformed("the wrong number of arguments")));
}

#[test]
fn start_function_runs_first() {
    let mut asm = Asm::default();
    let none = asm.ty(&[], &[]);
    let get = asm.ty(&[], &[I32]);
    asm.global(I32, 1);
    let init = asm.func("", none, &[], &[0x41, 42, 0x24, 0]);
    asm.func("get", get, &[], &[0x23, 0]);
    asm.start = Some(init);
    assert_eq!(call(&asm.build(), "get", &[]), Ok(vec![42]));
}

#[test]
fn stops_when_told() {
    // loop { continue }
    let body = [0x03, 0x40, 0x0C, 0, 0x0B];
    let mut asm = Asm::default();
    let ty = asm.ty(&[], &[]);
    asm.func("spin", ty, &[], &body);
    let mut host = TestHost { budget: 5, ..Default::default() };
    assert_eq!(call_with(&asm.build(), "spin", &[], &mut host), Err(Trap::Stopped));
    assert_eq!(host.ticks, 5);
    assert_eq!(one(&[], &[], &[], &[0x00], &[]), Err(Trap::Unreachable));
}

fn i32_op(op: u8, a: u32, b: u32) -> Result<u32, Trap> {
    one(&[I32, I32], &[I32], &[], &[0x20, 0, 0x20, 1, op], &[a as u64, b as u64]).map(|r| r[0] as u32)
}

fn i64_op(op: u8, a: u64, b: u64) -> Result<u64, Trap> {
    one(&[I64, I64], &[I64], &[], &[0x20, 0, 0x20, 1, op], &[a, b]).map(|r| r[0])
}

fn unary(from: u8, to: u8, op: &[u8], a: u64) -> Result<u64, Trap> {
    let mut body = vec![0x20, 0];
    body.extend_from_slice(op);
    one(&[from], &[to], &[], &body, &[a]).map(|r| r[0])
}

#[test]
fn integer_arithmetic() {
    let min = i32::MIN as u32;
    assert_eq!(i32_op(0x6B, 3, 5), Ok(-2i32 as u32));
    assert_eq!(i32_op(0x6C, 0x10000, 0x10000), Ok(0));
    assert_eq!(i32_op(0x6D, -7i32 as u32, 2), Ok(-3i32 as u32));
    assert_eq!(i32_op(0x6E, -7i32 as u32, 2), Ok(0x7FFF_FFFC));
    assert_eq!(i32_op(0x6F, -7i32 as u32, 2), Ok(-1i32 as u32));
    assert_eq!(i32_op(0x70, -7i32 as u32, 2), Ok(1));
    for op in [0x6D, 0x6E, 0x6F, 0x70] {
        assert_eq!(i32_op(op, 1, 0), Err(Trap::DivideByZero));
    }
    assert_eq!(i32_op(0x6D, min, -1i32 as u32), Err(Trap::IntegerOverflow));
    assert_eq!(i32_op(0x6F, min, -1i32 as u32), Ok(0));
    assert_eq!(i32_op(0x74, 1, 33), Ok(2)); // shifts count modulo 32
    assert_eq!(i32_op(0x75, min, 31), Ok(0xFFFF_FFFF));
    assert_eq!(i32_op(0x76, min, 31), Ok(1));
    assert_eq!(i32_op(0x77, 0x8000_0001, 1), Ok(3));
    assert_eq!(i32_op(0x78, 3, 33), Ok(0x8000_0001));
    assert_eq!(i32_op(0x48, -1i32 as u32, 1), Ok(1)); // lt_s
    assert_eq!(i32_op(0x49, -1i32 as u32, 1), Ok(0)); // lt_u
    assert_eq!(i32_op(0x4E, 1, -1i32 as u32), Ok(1)); // ge_s
    assert_eq!(i32_op(0x4F, 1, -1i32 as u32), Ok(0)); // ge_u
    assert_eq!(unary(I32, I32, &[0x67], 1), Ok(31));
    assert_eq!(unary(I32, I32, &[0x68], 0), Ok(32));
    assert_eq!(unary(I32, I32, &[0x69], 0xF0F0), Ok(8));
    assert_eq!(unary(I32, I32, &[0x45], 0), Ok(1));

    let min = i64::MIN as u64;
    assert_eq!(i64_op(0x7E, 1 << 40, 1 << 30), Ok(0));
    assert_eq!(i64_op(0x7F, -7i64 as u64, 2), Ok(-3i64 as u64));
    assert_eq!(i64_op(0x80, -7i64 as u64, 2), Ok(0x7FFF_FFFF_FFFF_FFFC));
    assert_eq!(i64_op(0x81, -7i64 as u64, 2), Ok(-1i64 as u64));
    assert_eq!(i64_op(0x82, -7i64 as u64, 2), Ok(1));
    for op in [0x7F, 0x80, 0x81, 0x82] {
        assert_eq!(i64_op(op, 1, 0), Err(Trap::DivideByZero));
    }
    assert_eq!(i64_op(0x7F, min, -1i64 as u64), Err(Trap::IntegerOverflow));
    assert_eq!(i64_op(0x81, min, -1i64 as u64), Ok(0));
    assert_eq!(i64_op(0x86, 1, 65), Ok(2));
    assert_eq!(i64_op(0x87, min, 63), Ok(u64::MAX));
    assert_eq!(i64_op(0x88, min, 63), Ok(1));
    assert_eq!(i64_op(0x89, min | 1, 1), Ok(3));
    assert_eq!(i64_op(0x8A, 3, 1), Ok(min | 1));
    assert_eq!(unary(I64, I64, &[0x79], 1), Ok(63));
    assert_eq!(unary(I64, I64, &[0x7B], u64::MAX), Ok(64));
    assert_eq!(unary(I64, I32, &[0x50], 0), Ok(1));
}

#[test]
fn conversions() {
    assert_eq!(unary(I64, I32, &[0xA7], 0x1_2345_6789), Ok(0x2345_6789));
    assert_eq!(unary(I32, I64, &[0xAC], 0xFFFF_FFFF), Ok(u64::MAX));
    assert_eq!(unary(I32, I64, &[0xAD], 0xFFFF_FFFF), Ok(0xFFFF_FFFF));
    assert_eq!(unary(I32, I32, &[0xC0], 0x80), Ok(0xFFFF_FF80));
    assert_eq!(unary(I32, I32, &[0xC1], 0x8000), Ok(0xFFFF_8000));
    assert_eq!(unary(I64, I64, &[0xC2], 0x7F), Ok(0x7F));
    assert_eq!(unary(I64, I64, &[0xC3], 0xFFFF), Ok(u64::MAX));
    assert_eq!(unary(I64, I64, &[0xC4], 0x8000_0000), Ok(0xFFFF_FFFF_8000_0000));

    let d = |x: f64| x.to_bits();
    let s = |x: f32| x.to_bits() as u64;
    // Float to integer: towards zero, and a trap when it does not fit.
    assert_eq!(unary(F64, I32, &[0xAA], d(-3.99)), Ok(-3i32 as u32 as u64));
    assert_eq!(unary(F64, I32, &[0xAA], d(2147483647.9)), Ok(0x7FFF_FFFF));
    assert_eq!(unary(F64, I32, &[0xAA], d(2147483648.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F64, I32, &[0xAA], d(-2147483648.9)), Ok(0x8000_0000));
    assert_eq!(unary(F64, I32, &[0xAA], d(-2147483649.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F64, I32, &[0xAA], d(f64::NAN)), Err(Trap::BadConversion));
    assert_eq!(unary(F64, I32, &[0xAB], d(-0.9)), Ok(0));
    assert_eq!(unary(F64, I32, &[0xAB], d(-1.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F64, I32, &[0xAB], d(4294967295.5)), Ok(0xFFFF_FFFF));
    assert_eq!(unary(F64, I32, &[0xAB], d(4294967296.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F32, I32, &[0xA8], s(-2147483648.0)), Ok(0x8000_0000));
    assert_eq!(unary(F32, I32, &[0xA8], s(2147483648.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F32, I32, &[0xA9], s(3e9)), Ok(3_000_000_000));
    assert_eq!(unary(F64, I64, &[0xB0], d(-9223372036854775808.0)), Ok(i64::MIN as u64));
    assert_eq!(unary(F64, I64, &[0xB0], d(9223372036854775808.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F64, I64, &[0xB1], d(18446744073709549568.0)), Ok(18446744073709549568));
    assert_eq!(unary(F64, I64, &[0xB1], d(18446744073709551616.0)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F64, I64, &[0xB1], d(f64::INFINITY)), Err(Trap::IntegerOverflow));
    assert_eq!(unary(F32, I64, &[0xAE], s(-1.5e10)), Ok(-15_000_000_512i64 as u64));
    assert_eq!(unary(F32, I64, &[0xAF], s(f32::NAN)), Err(Trap::BadConversion));
    // The saturating kind never traps.
    assert_eq!(unary(F64, I32, &[0xFC, 2], d(1e30)), Ok(0x7FFF_FFFF));
    assert_eq!(unary(F64, I32, &[0xFC, 2], d(-1e30)), Ok(0x8000_0000));
    assert_eq!(unary(F64, I32, &[0xFC, 2], d(f64::NAN)), Ok(0));
    assert_eq!(unary(F64, I32, &[0xFC, 3], d(-5.0)), Ok(0));
    assert_eq!(unary(F32, I32, &[0xFC, 0], s(-7.9)), Ok(-7i32 as u32 as u64));
    assert_eq!(unary(F32, I32, &[0xFC, 1], s(1e30)), Ok(0xFFFF_FFFF));
    assert_eq!(unary(F32, I64, &[0xFC, 4], s(-1e30)), Ok(i64::MIN as u64));
    assert_eq!(unary(F32, I64, &[0xFC, 5], s(1e30)), Ok(u64::MAX));
    assert_eq!(unary(F64, I64, &[0xFC, 6], d(-2.5)), Ok(-2i64 as u64));
    assert_eq!(unary(F64, I64, &[0xFC, 7], d(1e30)), Ok(u64::MAX));
    // Integer to float.
    assert_eq!(unary(I32, F64, &[0xB7], -3i32 as u32 as u64), Ok(d(-3.0)));
    assert_eq!(unary(I32, F64, &[0xB8], 0xFFFF_FFFF), Ok(d(4294967295.0)));
    assert_eq!(unary(I64, F64, &[0xB9], -3i64 as u64), Ok(d(-3.0)));
    assert_eq!(unary(I64, F64, &[0xBA], u64::MAX), Ok(d(18446744073709551616.0)));
    assert_eq!(unary(I32, F32, &[0xB2], -3i32 as u32 as u64), Ok(s(-3.0)));
    assert_eq!(unary(I32, F32, &[0xB3], 0xFFFF_FFFF), Ok(s(4294967296.0)));
    assert_eq!(unary(I64, F32, &[0xB4], -3i64 as u64), Ok(s(-3.0)));
    assert_eq!(unary(I64, F32, &[0xB5], 16777217), Ok(s(16777216.0)));
    assert_eq!(unary(F64, F32, &[0xB6], d(0.1)), Ok(s(0.1)));
    assert_eq!(unary(F32, F64, &[0xBB], s(0.5)), Ok(d(0.5)));
    assert_eq!(unary(F32, I32, &[0xBC], s(1.0)), Ok(0x3F80_0000));
    assert_eq!(unary(I64, F64, &[0xBF], d(2.0)), Ok(d(2.0)));
}

#[test]
fn float_arithmetic() {
    let d = |x: f64| x.to_bits();
    let two = |op: u8, a: f64, b: f64| one(&[F64, F64], &[F64], &[], &[0x20, 0, 0x20, 1, op], &[d(a), d(b)]).map(|r| f64::from_bits(r[0]));
    let cmp = |op: u8, a: f64, b: f64| one(&[F64, F64], &[I32], &[], &[0x20, 0, 0x20, 1, op], &[d(a), d(b)]).map(|r| r[0]);
    assert_eq!(two(0xA0, 0.1, 0.2), Ok(0.1 + 0.2));
    assert_eq!(two(0xA1, 1.0, 0.25), Ok(0.75));
    assert_eq!(two(0xA2, 1.5, -4.0), Ok(-6.0));
    assert_eq!(two(0xA3, 1.0, 3.0), Ok(1.0 / 3.0));
    assert_eq!(two(0xA3, 1.0, 0.0), Ok(f64::INFINITY));
    assert_eq!(two(0xA4, 2.0, -3.0), Ok(-3.0));
    assert_eq!(two(0xA5, 2.0, -3.0), Ok(2.0));
    assert!(two(0xA4, 2.0, f64::NAN).unwrap().is_nan());
    assert!(two(0xA5, f64::NAN, 2.0).unwrap().is_nan());
    assert!(two(0xA4, 0.0, -0.0).unwrap().is_sign_negative());
    assert!(two(0xA5, -0.0, 0.0).unwrap().is_sign_positive());
    assert_eq!(two(0xA6, 3.0, -0.0), Ok(-3.0));
    assert_eq!(cmp(0x63, 1.0, 2.0), Ok(1));
    assert_eq!(cmp(0x66, 1.0, 2.0), Ok(0));
    assert_eq!(cmp(0x61, f64::NAN, f64::NAN), Ok(0));
    assert_eq!(cmp(0x62, f64::NAN, f64::NAN), Ok(1));
    assert_eq!(unary(F64, F64, &[0x99], d(-2.5)), Ok(d(2.5)));
    assert_eq!(unary(F64, F64, &[0x9A], d(2.5)), Ok(d(-2.5)));
    assert_eq!(unary(F64, F64, &[0x9F], d(2.0)), Ok(d(std::f64::consts::SQRT_2)));
    assert_eq!(unary(F64, F64, &[0x9C], d(-2.5)), Ok(d(-3.0)));

    let s = |x: f32| x.to_bits() as u64;
    let two = |op: u8, a: f32, b: f32| {
        one(&[F32, F32], &[F32], &[], &[0x20, 0, 0x20, 1, op], &[s(a), s(b)]).map(|r| f32::from_bits(r[0] as u32))
    };
    assert_eq!(two(0x92, 0.1, 0.2), Ok(0.1f32 + 0.2f32));
    assert_eq!(two(0x95, 1.0, 3.0), Ok(1.0f32 / 3.0));
    assert_eq!(two(0x96, 2.0, -3.0), Ok(-3.0));
    assert_eq!(two(0x97, 2.0, -3.0), Ok(2.0));
    assert_eq!(two(0x98, 3.0, -1.0), Ok(-3.0));
    for x in [2.0f32, 0.1, 1e-40, 3.4e38, 16777217.0] {
        assert_eq!(unary(F32, F32, &[0x91], s(x)), Ok(s(x.sqrt())));
    }
    assert_eq!(unary(F32, F32, &[0x8D], s(1.25)), Ok(s(2.0)));
    assert_eq!(unary(F32, F32, &[0x8E], s(-1.25)), Ok(s(-2.0)));
    assert_eq!(unary(F32, F32, &[0x8F], s(-1.75)), Ok(s(-1.0)));
    assert_eq!(unary(F32, F32, &[0x90], s(2.5)), Ok(s(2.0)));
    assert_eq!(unary(F32, F32, &[0x8B], s(-1.0)), Ok(s(1.0)));
    assert_eq!(unary(F32, F32, &[0x8C], s(-1.0)), Ok(s(1.0)));
    // Constants in the code.
    let mut body = vec![0x44];
    body.extend_from_slice(&1.5f64.to_le_bytes());
    body.push(0x43);
    body.extend_from_slice(&2.5f32.to_le_bytes());
    body.extend_from_slice(&[0xBB, 0xA0]);
    assert_eq!(one(&[], &[F64], &[], &body, &[]), Ok(vec![d(4.0)]));
}

/// The float helpers give, bit for bit, what the standard library gives.
#[test]
fn float_helpers_match_the_standard_library() {
    let mut values = vec![
        0.0, -0.0, 0.5, -0.5, 0.4, -0.4, 0.6, -0.6, 1.0, -1.0, 1.5, -1.5, 2.5, -2.5, 3.5, 2.0, 4.0, 9.0, 0.1, 1e-300, 5e-324, 1e-310,
        f64::MIN_POSITIVE, f64::MAX, f64::MIN, f64::INFINITY, f64::NEG_INFINITY, 4503599627370495.5, 4503599627370496.0,
        9007199254740993.0, 0.49999999999999994, -0.49999999999999994, 1e15 + 0.5,
    ];
    let mut x = 0x9E3779B97F4A7C15u64;
    for i in 0..20000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        // Every other one near whole numbers, where the rounding is decided.
        values.push(if i % 2 == 0 { f64::from_bits(x) } else { (x >> 40) as f64 / 8.0 - 1000.0 });
    }
    let same = |a: f64, b: f64, what: &str, x: f64| {
        assert!(a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()), "{what}({x:e}): {a:e}, the standard library says {b:e}");
    };
    for &x in &values {
        same(trunc(x), x.trunc(), "trunc", x);
        same(floor(x), x.floor(), "floor", x);
        same(ceil(x), x.ceil(), "ceil", x);
        same(nearest(x), x.round_ties_even(), "nearest", x);
        same(sqrt(x), x.sqrt(), "sqrt", x);
        same(sqrt(x.abs()), x.abs().sqrt(), "sqrt", x.abs());
    }
    assert!(sqrt(f64::NAN).is_nan() && floor(f64::NAN).is_nan() && nearest(f64::NAN).is_nan());
}

// The apps the kernel carries: real programs from the Rust compiler.

const HELLO: &[u8] = include_bytes!("../../../kernel/src/apps/hello.wasm");
const PRIMES: &[u8] = include_bytes!("../../../kernel/src/apps/primes.wasm");
const GUESS: &[u8] = include_bytes!("../../../kernel/src/apps/guess.wasm");
const MANDEL: &[u8] = include_bytes!("../../../kernel/src/apps/mandel.wasm");

fn app(file: &[u8], args: &'static str, lines: &[&'static str]) -> (Result<Vec<u64>, Trap>, String) {
    let mut host = TestHost { args, lines: lines.to_vec(), ..Default::default() };
    let result = call_with(file, "main", &[], &mut host);
    (result, host.out)
}

#[test]
fn app_hello() {
    assert_eq!(app(HELLO, "", &[]), (Ok(vec![]), "Hello, world! I am an app in the sandbox.\n".to_string()));
    assert_eq!(app(HELLO, " Maja ", &[]), (Ok(vec![]), "Hello, Maja! I am an app in the sandbox.\n".to_string()));
    let module = Module::parse(HELLO).unwrap();
    assert!(module.imports().iter().all(|i| i.module == "bee"));
}

#[test]
fn app_primes() {
    let (result, out) = app(PRIMES, "50", &[]);
    assert_eq!(result, Ok(vec![]));
    assert_eq!(out, "2 3 5 7 11 13 17 19 23 29 31 37 41 43 47\n15 prime numbers up to 50 (0 ms)\n");
    // A megabyte of memory asked for and used.
    let (result, out) = app(PRIMES, "1000000", &[]);
    assert_eq!(result, Ok(vec![]));
    assert_eq!(out, "78498 prime numbers up to 1000000 (0 ms)\n");
    let (result, out) = app(PRIMES, "many", &[]);
    assert_eq!(result, Err(Trap::Exit(2)));
    assert!(out.starts_with("usage: primes"), "{out}");
}

#[test]
fn app_guess() {
    let (result, out) = app(GUESS, "37", &["50", "bee", "25", "37"]);
    assert_eq!(result, Ok(vec![]));
    let lines: Vec<&str> = out.lines().skip(1).collect();
    assert_eq!(lines, ["Lower.", "A number, please.", "Higher.", "Yes, 37! Found in 3 tries."]);
    let (_, out) = app(GUESS, "37", &["1"]);
    assert!(out.ends_with("Higher.\nIt was 37.\n"), "{out}");
    // Without a number the clock picks one from 1 to 100: found by halving.
    let (_, out) = app(GUESS, "", &["0"]);
    let secret: u32 = out.trim_end().rsplit(' ').next().unwrap().trim_end_matches('.').parse().unwrap();
    assert!((1..=100).contains(&secret), "{out}");
}

const TODO: &[u8] = include_bytes!("../../../kernel/src/apps/todo.wasm");

/// An app that keeps a file: every run is a new instance, the file stays.
#[test]
fn app_todo_keeps_its_list() {
    let mut host = TestHost::default();
    let mut todo = |args: &'static str| {
        host.args = args;
        host.out.clear();
        let result = call_with(TODO, "main", &[], &mut host);
        (result, host.out.clone(), host.files.get("list.txt").map(|f| String::from_utf8_lossy(f).into_owned()))
    };
    assert_eq!(todo(""), (Ok(vec![]), "Nothing to do. ('todo add TEXT' adds something)\n".to_string(), None));
    assert_eq!(todo("add feed the bees").1, "  1. feed the bees\n");
    assert_eq!(todo("add  paint the hive ").2.as_deref(), Some("feed the bees\npaint the hive\n"));
    assert_eq!(todo("").1, "  1. feed the bees\n  2. paint the hive\n");
    assert_eq!(todo("done 1").1, "Done: feed the bees\n  1. paint the hive\n");
    let (result, out, list) = todo("done 7");
    assert_eq!(result, Err(Trap::Exit(1)));
    assert_eq!(out, "todo: there is no number '7' on the list (1 to 1)\n");
    assert_eq!(list.as_deref(), Some("paint the hive\n"));
    assert_eq!(todo("sing").0, Err(Trap::Exit(2)));
    assert_eq!(todo("clear"), (Ok(vec![]), "The list is empty.\n".to_string(), None));
}

const LIFE: &[u8] = include_bytes!("../../../kernel/src/apps/life.wasm");

/// An app that draws: the pictures it hands over are what the rules say.
#[test]
fn app_life_draws_what_the_rules_say() {
    let cells = |frame: &[u32]| -> Vec<(usize, usize)> {
        let mut alive = Vec::new();
        for y in 0..80 {
            for x in 0..128 {
                if frame[y * 4 * 512 + x * 4] != 0x181408 {
                    alive.push((x, y));
                }
            }
        }
        alive
    };
    let run = |args: &'static str, frames: usize| {
        let mut host = TestHost { args, close_after: frames, ..Default::default() };
        assert_eq!(call_with(LIFE, "main", &[], &mut host), Ok(vec![]));
        assert_eq!(host.frames.len(), frames);
        assert!(host.frames.iter().all(|f| f.len() == 512 * 320));
        assert_eq!(host.out, "");
        host.frames
    };
    // A glider is the same shape four steps later, one cell down and right.
    let frames = run("glider", 9);
    let start = cells(&frames[0]);
    assert_eq!(start, [(11, 10), (12, 11), (10, 12), (11, 12), (12, 12)]);
    let moved = |by: usize| start.iter().map(|&(x, y)| (x + by, y + by)).collect::<Vec<_>>();
    assert_ne!(cells(&frames[1]), start);
    assert_eq!(cells(&frames[4]), moved(1));
    assert_eq!(cells(&frames[8]), moved(2));
    // A block never changes, but its cells grow old (another color).
    let frames = run("block", 6);
    assert_eq!(cells(&frames[5]), [(10, 10), (11, 10), (10, 11), (11, 11)]);
    assert_eq!((frames[0][40 * 512 + 40], frames[5][40 * 512 + 40]), (0xf5b301, 0x9a6a00));
    // Without a pattern: a quarter of the cells, more or less, from the clock.
    let alive = cells(&run("", 1)[0]).len();
    assert!((2000..3200).contains(&alive), "{alive} cells");
}

#[test]
fn app_mandel() {
    let (result, out) = app(MANDEL, "40", &[]);
    assert_eq!(result, Ok(vec![]));
    // The same sums on this machine: the picture must be identical.
    let (width, height) = (40usize, 12usize);
    let mut expected = String::new();
    for row in 0..height {
        let mut line = String::new();
        let ci = (row as f64 / (height - 1) as f64) * 2.4 - 1.2;
        for column in 0..width {
            let cr = (column as f64 / (width - 1) as f64) * 3.2 - 2.2;
            let (mut zr, mut zi) = (0.0f64, 0.0f64);
            let mut steps = 0;
            while steps < 90 && zr * zr + zi * zi <= 4.0 {
                (zr, zi) = (zr * zr - zi * zi + cr, 2.0 * zr * zi + ci);
                steps += 1;
            }
            line.push(if steps == 90 { '@' } else { b" .:-=+*#%@"[steps % 9] as char });
        }
        expected.push_str(line.trim_end());
        expected.push('\n');
    }
    assert_eq!(out, expected);
    assert!(out.contains("@@@@"));
}

#[test]
fn an_app_gets_no_more_memory_than_allowed() {
    let module = Module::parse(PRIMES).unwrap();
    let mut instance = Instance::new(&module, Limits { pages: 8, ..Limits::default() }).unwrap();
    let mut host = TestHost { args: "5000000", ..Default::default() };
    let result = instance.invoke(module.export("main").unwrap(), &[], &mut host);
    // Its allocator gets "no" and the program gives up by itself.
    assert!(matches!(result, Err(Trap::Exit(101)) | Err(Trap::Unreachable)), "{result:?} {}", host.out);
    assert!(instance.memory.len() <= 8 * PAGE);
}

// Damaged files: an error or nonsense, never a panic or an endless run.

fn survive(file: &[u8]) {
    let Ok(module) = Module::parse(file) else { return };
    let small = Limits { pages: 64, stack: 4096, calls: 64 };
    let Ok(mut instance) = Instance::new(&module, small) else { return };
    let mut host = TestHost { budget: 3, args: "7", ..Default::default() };
    if instance.start(&mut host).is_err() {
        return;
    }
    if let Some(main) = module.export("main") {
        let args = vec![0; module.signature(main).unwrap().0];
        let _ = instance.invoke(main, &args, &mut host);
    }
}

#[test]
fn cut_off_files_are_refused() {
    for file in [HELLO, GUESS] {
        let mut whole = 0;
        for len in 0..file.len() {
            match Module::parse(&file[..len]) {
                Ok(_) => whole += 1,
                Err(trap) => assert!(matches!(trap, Trap::Malformed(_))),
            }
            survive(&file[..len]);
        }
        // Only a cut between two sections leaves a program (a smaller one).
        assert!(whole <= 4, "{whole} cuts were accepted");
    }
    assert_eq!(Module::parse(b"").err(), Some(Trap::Malformed("no WebAssembly header")));
    assert_eq!(Module::parse(b"#!/bin/sh\necho hi\n").err(), Some(Trap::Malformed("no WebAssembly header")));
    assert_eq!(Module::parse(b"\0asm\x02\0\0\0").err(), Some(Trap::Malformed("an unknown WebAssembly version")));
    assert!(Module::parse(b"\0asm\x01\0\0\0").is_ok()); // an empty program
}

#[test]
fn changed_bytes_do_no_harm() {
    // Every byte of the program is changed once, in one of four ways.
    let file = HELLO;
    let mut copy = file.to_vec();
    for at in 0..file.len() {
        copy[at] = file[at] ^ [0x01, 0xFF, 0x80, 0x10][at % 4];
        survive(&copy);
        copy[at] = file[at];
    }
}

#[test]
fn programs_that_lie_are_refused_or_trap() {
    // A list said to hold four thousand million entries.
    let mut file = b"\0asm\x01\0\0\0".to_vec();
    file.extend_from_slice(&[1, 5, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
    assert_eq!(Module::parse(&file).err(), Some(Trap::Malformed("a list is longer than the file")));
    // Four thousand million local variables.
    let mut asm = Asm::default();
    let ty = asm.ty(&[], &[]);
    asm.func("f", ty, &[], &[]);
    asm.codes[0] = vec![8, 1, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F, I32, 0x0B];
    assert_eq!(Module::parse(&asm.build()).err(), Some(Trap::Malformed("too many variables in a function")));
    // Taking from an empty stack, a jump too far out, an unknown function,
    // variable or instruction, an `else` on its own.
    assert_eq!(one(&[], &[I32], &[], &[0x6A], &[]), Err(Trap::Malformed("the stack is empty")));
    assert_eq!(one(&[], &[I32], &[], &[], &[]), Err(Trap::Malformed("the stack is empty")));
    assert_eq!(one(&[], &[], &[], &[0x0C, 1], &[]), Err(Trap::Malformed("a jump out of nowhere")));
    assert_eq!(one(&[], &[], &[], &[0x10, 9], &[]), Err(Trap::Malformed("an unknown function")));
    assert_eq!(one(&[], &[], &[], &[0x20, 0], &[]), Err(Trap::Malformed("an unknown variable")));
    assert_eq!(one(&[], &[], &[], &[0x23, 0], &[]), Err(Trap::Malformed("an unknown variable")));
    assert_eq!(one(&[], &[], &[], &[0xFD, 0], &[]), Err(Trap::Malformed("an instruction this OS does not know")));
    assert_eq!(one(&[], &[], &[], &[0x05], &[]), Err(Trap::Malformed("an else without an if")));
    assert_eq!(one(&[], &[], &[], &[0x02, 0x40], &[]), Err(Trap::Malformed("the file ends early")));
    // Values left on the stack by a function without results are dropped;
    // a function that leaves too few for its caller is caught.
    assert_eq!(one(&[], &[], &[], &[0x41, 1, 0x41, 2], &[]), Ok(vec![]));
    // An import of memory is refused: the app gets its own.
    let mut asm = Asm::default();
    asm.ty(&[], &[]);
    let mut import = name("env");
    import.extend(name("memory"));
    import.extend_from_slice(&[2, 0, 1]);
    asm.imports.push(import);
    assert_eq!(Module::parse(&asm.build()).err(), Some(Trap::Malformed("it imports something other than a function")));
    // Pushing values in an endless recursion ends at the stack limit.
    let mut asm = Asm::default();
    let ty = asm.ty(&[], &[]);
    asm.func("f", ty, &[I64; 16], &[0x10, 0]);
    let module = Module::parse(&asm.build()).unwrap();
    let mut instance = Instance::new(&module, Limits { pages: 1, stack: 1000, calls: 1 << 20 }).unwrap();
    assert_eq!(instance.invoke(0, &[], &mut TestHost::default()), Err(Trap::StackOverflow));
}
