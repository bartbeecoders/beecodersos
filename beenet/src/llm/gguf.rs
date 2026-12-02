//! Reading a GGUF file: the format language models are published in
//! (llama.cpp's; most models on Hugging Face have one).
//!
//! A GGUF file is a header, a list of named settings ("llama.block_count" =
//! 30, the tokenizer's word list, ...), a list of named tensors (the model's
//! weights: name, shape, number format, where) and then the weights
//! themselves. All numbers are little-endian.
//!
//! The file is untrusted (it was downloaded): every length is checked against
//! what is left of the file before anything is read or reserved, and nothing
//! here panics on a damaged file.

use alloc::vec::Vec;

/// Number formats of tensors this engine can use.
pub const F32: u32 = 0;
pub const Q8_0: u32 = 8;

/// No sensible file has more of these; a damaged one may claim billions.
const MAX_SETTINGS: u64 = 4096;
const MAX_TENSORS: u64 = 65_536;

/// Why a file cannot be used.
pub type Problem = &'static str;

const CUT: Problem = "the file is cut short or damaged";

/// A setting's value. Lists stay in the file: see [`Gguf::strings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value<'a> {
    Int(i64),
    Float(f32),
    Bool(bool),
    Text(&'a [u8]),
    /// A list: its element type, how many, and where its first element is.
    List(u32, usize, usize),
}

/// A tensor: a block of the model's weights.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor<'a> {
    pub name: &'a [u8],
    /// Its shape, innermost first (for a matrix: columns, then rows).
    pub dims: [usize; 4],
    pub n_dims: usize,
    /// Its number format ([`F32`], [`Q8_0`], ...).
    pub kind: u32,
    /// Where its bytes are in the file, and how many (checked to be inside).
    pub at: usize,
    pub len: usize,
}

impl Tensor<'_> {
    /// How many numbers it holds.
    pub fn count(&self) -> usize {
        self.dims[..self.n_dims].iter().product()
    }
}

/// A parsed GGUF file: its settings and tensors, pointing into the file.
pub struct Gguf<'a> {
    data: &'a [u8],
    settings: Vec<(&'a [u8], Value<'a>)>,
    pub tensors: Vec<Tensor<'a>>,
}

/// Reads the file front to back, never past its end.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Problem> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.data.len()).ok_or(CUT)?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32, Problem> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| CUT)?))
    }

    fn u64(&mut self) -> Result<u64, Problem> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| CUT)?))
    }

    /// A length or count that must fit in what is left of the file when
    /// each item takes at least `each` bytes.
    fn count(&mut self, each: usize) -> Result<usize, Problem> {
        let n = self.u64()?;
        let left = (self.data.len() - self.at) / each.max(1);
        if n > left as u64 {
            return Err(CUT);
        }
        Ok(n as usize)
    }

    fn text(&mut self) -> Result<&'a [u8], Problem> {
        let len = self.count(1)?;
        self.take(len)
    }

    fn value(&mut self, kind: u32) -> Result<Value<'a>, Problem> {
        Ok(match kind {
            0 => Value::Int(self.take(1)?[0] as i64),
            1 => Value::Int(self.take(1)?[0] as i8 as i64),
            2 => Value::Int(u16::from_le_bytes(self.take(2)?.try_into().map_err(|_| CUT)?) as i64),
            3 => Value::Int(i16::from_le_bytes(self.take(2)?.try_into().map_err(|_| CUT)?) as i64),
            4 => Value::Int(self.u32()? as i64),
            5 => Value::Int(self.u32()? as i32 as i64),
            6 => Value::Float(f32::from_bits(self.u32()?)),
            7 => Value::Bool(self.take(1)?[0] != 0),
            8 => Value::Text(self.text()?),
            9 => {
                let kind = self.u32()?;
                let each = element_size(kind).ok_or("the file has a list this OS cannot read")?;
                let count = self.count(each)?;
                let first = self.at;
                if kind == 8 {
                    for _ in 0..count {
                        self.text()?;
                    }
                } else {
                    self.take(count * each)?;
                }
                Value::List(kind, count, first)
            }
            10 => Value::Int(self.u64()?.min(i64::MAX as u64) as i64),
            11 => Value::Int(self.u64()? as i64),
            // A 64-bit float: nothing this engine needs is stored as one.
            12 => Value::Float({
                self.take(8)?;
                0.0
            }),
            _ => return Err("the file has a setting of an unknown kind"),
        })
    }
}

/// Bytes one list element takes at least (a text: its length field).
fn element_size(kind: u32) -> Option<usize> {
    match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        8 | 10..=12 => Some(8),
        _ => None, // lists of lists: no model uses them
    }
}

impl<'a> Gguf<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Gguf<'a>, Problem> {
        let mut r = Reader { data, at: 0 };
        if r.take(4).map_err(|_| "not a GGUF model file")? != b"GGUF" {
            return Err("not a GGUF model file");
        }
        let version = r.u32()?;
        if !(2..=3).contains(&version) {
            return Err("a GGUF version this OS cannot read");
        }
        let (n_tensors, n_settings) = (r.u64()?, r.u64()?);
        if n_tensors > MAX_TENSORS || n_settings > MAX_SETTINGS {
            return Err(CUT);
        }
        let mut settings = Vec::new();
        for _ in 0..n_settings {
            let name = r.text()?;
            let kind = r.u32()?;
            settings.push((name, r.value(kind)?));
        }
        let mut found = Vec::new();
        for _ in 0..n_tensors {
            let name = r.text()?;
            let n_dims = r.u32()? as usize;
            if n_dims > 4 {
                return Err("the file has a tensor with more than 4 dimensions");
            }
            let mut dims = [1usize; 4];
            let mut count = 1usize;
            for d in dims.iter_mut().take(n_dims) {
                *d = usize::try_from(r.u64()?).map_err(|_| CUT)?;
                count = count.checked_mul(*d).ok_or(CUT)?;
            }
            let kind = r.u32()?;
            let offset = usize::try_from(r.u64()?).map_err(|_| CUT)?;
            found.push((name, dims, n_dims, kind, offset, count));
        }
        // The weights start at the next multiple of the alignment.
        let mut gguf = Gguf { data, settings, tensors: Vec::new() };
        let align = match gguf.int("general.alignment") {
            Some(a) if (1..=4096).contains(&a) => a as usize,
            Some(_) => return Err(CUT),
            None => 32,
        };
        let start = r.at.checked_next_multiple_of(align).ok_or(CUT)?;
        for (name, dims, n_dims, kind, offset, count) in found {
            // Formats this engine does not know keep length 0: asking for
            // such a tensor fails later, with its name.
            let len = match kind {
                F32 => count.checked_mul(4).ok_or(CUT)?,
                Q8_0 if count % 32 == 0 => count / 32 * 34,
                _ => 0,
            };
            let at = start.checked_add(offset).ok_or(CUT)?;
            if at.checked_add(len).is_none_or(|end| end > data.len()) {
                return Err(CUT);
            }
            gguf.tensors.push(Tensor { name, dims, n_dims, kind, at, len });
        }
        Ok(gguf)
    }

    pub fn value(&self, name: &str) -> Option<Value<'a>> {
        self.settings.iter().find(|(n, _)| *n == name.as_bytes()).map(|(_, v)| *v)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        match self.value(name)? {
            Value::Int(v) => Some(v),
            _ => None,
        }
    }

    pub fn float(&self, name: &str) -> Option<f32> {
        match self.value(name)? {
            Value::Float(v) => Some(v),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&'a str> {
        match self.value(name)? {
            Value::Text(v) => core::str::from_utf8(v).ok(),
            _ => None,
        }
    }

    /// The texts of a list setting (empty when it is no list of texts).
    pub fn strings(&self, name: &str) -> impl Iterator<Item = &'a [u8]> + 'a {
        let (count, first) = match self.value(name) {
            Some(Value::List(8, count, first)) => (count, first),
            _ => (0, 0),
        };
        let mut r = Reader { data: self.data, at: first };
        // `parse` walked this list already: every text is inside the file.
        (0..count).map(move |_| r.text().unwrap_or(&[]))
    }

    /// The numbers of a list of 32-bit integers (empty when it is none).
    pub fn ints(&self, name: &str) -> impl Iterator<Item = i64> + 'a {
        let (count, first) = match self.value(name) {
            Some(Value::List(4 | 5, count, first)) => (count, first),
            _ => (0, 0),
        };
        let mut r = Reader { data: self.data, at: first };
        (0..count).map(move |_| r.u32().unwrap_or(0) as i32 as i64)
    }

    pub fn tensor(&self, name: &str) -> Option<&Tensor<'a>> {
        self.tensors.iter().find(|t| t.name == name.as_bytes())
    }
}

/// A 16-bit float's value as a 32-bit one (the scales of Q8_0 blocks),
/// without floating-point arithmetic.
pub fn half_to_f32(half: u16) -> f32 {
    let sign = ((half & 0x8000) as u32) << 16;
    let exponent = ((half >> 10) & 0x1F) as u32;
    let fraction = (half & 0x3FF) as u32;
    let bits = match (exponent, fraction) {
        (0, 0) => 0,
        (0, f) => {
            // A subnormal: shift until the leading 1 is where a normal
            // number has its hidden one.
            let shift = f.leading_zeros() - 21;
            ((113 - shift) << 23) | ((f << shift) & 0x3FF) << 13
        }
        (31, f) => 0x7F80_0000 | f << 13,
        (e, f) => ((e + 112) << 23) | f << 13,
    };
    f32::from_bits(sign | bits)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Builds GGUF files for tests.
    #[derive(Default)]
    pub struct Builder {
        settings: Vec<u8>,
        n_settings: u64,
        tensors: Vec<(String, Vec<u64>, u32, Vec<u8>)>,
    }

    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u64).to_le_bytes());
        out.extend(s.as_bytes());
    }

    impl Builder {
        fn key(&mut self, name: &str, kind: u32) {
            text(&mut self.settings, name);
            self.settings.extend(kind.to_le_bytes());
            self.n_settings += 1;
        }

        pub fn int(&mut self, name: &str, v: u32) {
            self.key(name, 4);
            self.settings.extend(v.to_le_bytes());
        }

        pub fn float(&mut self, name: &str, v: f32) {
            self.key(name, 6);
            self.settings.extend(v.to_le_bytes());
        }

        pub fn text(&mut self, name: &str, v: &str) {
            self.key(name, 8);
            text(&mut self.settings, v);
        }

        pub fn strings(&mut self, name: &str, v: &[&str]) {
            self.key(name, 9);
            self.settings.extend(8u32.to_le_bytes());
            self.settings.extend((v.len() as u64).to_le_bytes());
            v.iter().for_each(|s| text(&mut self.settings, s));
        }

        pub fn ints(&mut self, name: &str, v: &[i32]) {
            self.key(name, 9);
            self.settings.extend(5u32.to_le_bytes());
            self.settings.extend((v.len() as u64).to_le_bytes());
            v.iter().for_each(|n| self.settings.extend(n.to_le_bytes()));
        }

        pub fn tensor(&mut self, name: &str, dims: &[u64], kind: u32, bytes: Vec<u8>) {
            self.tensors.push((name.into(), dims.to_vec(), kind, bytes));
        }

        pub fn build(&self) -> Vec<u8> {
            let mut out = b"GGUF".to_vec();
            out.extend(3u32.to_le_bytes());
            out.extend((self.tensors.len() as u64).to_le_bytes());
            out.extend(self.n_settings.to_le_bytes());
            out.extend(&self.settings);
            let mut offset = 0u64;
            for (name, dims, kind, bytes) in &self.tensors {
                text(&mut out, name);
                out.extend((dims.len() as u32).to_le_bytes());
                dims.iter().for_each(|d| out.extend(d.to_le_bytes()));
                out.extend(kind.to_le_bytes());
                out.extend(offset.to_le_bytes());
                offset += (bytes.len() as u64).next_multiple_of(32);
            }
            out.resize(out.len().next_multiple_of(32), 0);
            for (_, _, _, bytes) in &self.tensors {
                out.extend(bytes);
                out.resize(out.len().next_multiple_of(32), 0);
            }
            out
        }
    }

    fn sample() -> Vec<u8> {
        let mut b = Builder::default();
        b.text("general.architecture", "llama");
        b.int("llama.block_count", 2);
        b.float("llama.rope.freq_base", 10000.0);
        b.strings("tokenizer.ggml.tokens", &["a", "bc", ""]);
        b.ints("tokenizer.ggml.token_type", &[1, 3, 1]);
        b.tensor("norm", &[4], F32, [1.0f32, 2.0, 3.0, 4.0].iter().flat_map(|v| v.to_le_bytes()).collect());
        b.tensor("w", &[32, 2], Q8_0, vec![7; 68]);
        b.build()
    }

    #[test]
    fn settings_and_tensors() {
        let file = sample();
        let g = Gguf::parse(&file).unwrap();
        assert_eq!(g.text("general.architecture"), Some("llama"));
        assert_eq!(g.int("llama.block_count"), Some(2));
        assert_eq!(g.float("llama.rope.freq_base"), Some(10000.0));
        assert_eq!(g.int("missing"), None);
        assert_eq!(g.strings("tokenizer.ggml.tokens").collect::<Vec<_>>(), [&b"a"[..], b"bc", b""]);
        assert_eq!(g.ints("tokenizer.ggml.token_type").collect::<Vec<_>>(), [1, 3, 1]);
        assert_eq!(g.strings("llama.block_count").count(), 0);
        let norm = g.tensor("norm").unwrap();
        assert_eq!((norm.count(), norm.kind, norm.len), (4, F32, 16));
        assert_eq!(&file[norm.at..norm.at + 4], 1.0f32.to_le_bytes());
        let w = g.tensor("w").unwrap();
        assert_eq!((w.dims[0], w.dims[1], w.kind, w.len), (32, 2, Q8_0, 68));
        assert_eq!(w.at, norm.at + 32);
        assert!(g.tensor("nothing").is_none());
    }

    #[test]
    fn damaged_files_are_refused() {
        let file = sample();
        // Cut anywhere: an error, never a panic (the last tensor ends before
        // the padding, so the very end may be missing).
        for len in 0..file.len() - 28 {
            assert!(Gguf::parse(&file[..len]).is_err(), "cut at {len}");
        }
        assert!(Gguf::parse(&file).is_ok());
        assert_eq!(Gguf::parse(b"GGML and more bytes to read here").err(), Some("not a GGUF model file"));
        // Counts and lengths far larger than the file.
        for at in [8, 16, 24] {
            let mut bad = file.clone();
            bad[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            assert!(Gguf::parse(&bad).is_err());
            bad[at..at + 8].copy_from_slice(&3000u64.to_le_bytes());
            assert!(Gguf::parse(&bad).is_err());
        }
        // Every byte changed in turn: whatever comes out, no panic.
        for at in 0..file.len() {
            let mut bad = file.clone();
            bad[at] ^= 0xFF;
            if let Ok(g) = Gguf::parse(&bad) {
                let _ = g.strings("tokenizer.ggml.tokens").count() + g.ints("tokenizer.ggml.token_type").count();
                assert!(g.tensors.iter().all(|t| t.at + t.len <= bad.len()));
            }
        }
    }

    #[test]
    fn half_floats() {
        for (half, value) in [(0x3C00u16, 1.0f32), (0xC000, -2.0), (0x0000, 0.0), (0x3555, 0.33325195), (0x0001, 5.9604645e-8), (0x03FF, 6.097555e-5), (0x7BFF, 65504.0)] {
            assert_eq!(half_to_f32(half), value, "{half:#x}");
        }
        assert!(half_to_f32(0x7C00).is_infinite() && half_to_f32(0x7E00).is_nan());
    }
}
