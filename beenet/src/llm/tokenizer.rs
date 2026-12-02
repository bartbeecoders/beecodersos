//! Text to tokens and back: byte-pair encoding as GPT-2 introduced it
//! (`tokenizer.ggml.model = "gpt2"` in the model file).
//!
//! A model does not read letters but tokens: numbers that stand for pieces
//! of text ("Hello", " world", "ing"). The model file lists the pieces and
//! the merges: which two pieces may be joined into a longer one, the most
//! useful joins first. Encoding a word starts from its single bytes and keeps
//! joining the pair that comes first in that list.
//!
//! Before that, the text is cut into words the way the model was trained
//! (a "pre-tokenizer"): GPT-2's rule, where a word takes the one space before
//! it along; SmolLM also makes every digit a word of its own. The rules
//! speak of letters, digits and white space in all of Unicode; outside ASCII
//! this code knows the common white space and punctuation and takes
//! everything else for a letter, which is what it nearly always is.

use super::gguf::Gguf;
use alloc::string::String;
use alloc::vec::Vec;

/// A word longer than this is encoded in parts (joining is quadratic).
const MAX_WORD: usize = 256;

pub struct Tokenizer {
    /// The bytes of every token, one after the other, and where each starts.
    bytes: Vec<u8>,
    starts: Vec<u32>,
    /// Token numbers sorted by their bytes: to find a piece of text.
    sorted: Vec<u32>,
    /// Tokens that are commands to the model, not text (`<|im_end|>`).
    control: Vec<bool>,
    /// (left, right) -> (place in the merge list, the joined token), sorted.
    merges: Vec<(u64, u32, u32)>,
    /// Every digit is a word of its own.
    single_digits: bool,
    pub bos: Option<u32>,
    pub eos: Option<u32>,
}

/// GPT-2 writes a token's bytes as text: printable characters as
/// themselves, the others as the characters from U+0100 on. This is that
/// table, backwards: from a character to the byte it stands for.
fn byte_of(c: char) -> Option<u8> {
    let c = c as u32;
    let printable = |b: u32| (0x21..=0x7E).contains(&b) || (0xA1..=0xAC).contains(&b) || (0xAE..=0xFF).contains(&b);
    if c < 0x100 {
        return printable(c).then_some(c as u8);
    }
    // The others, in order: 0x00..=0x20, 0x7F..=0xA0, 0xAD.
    Some(match c - 0x100 {
        n @ 0..=0x20 => n as u8,
        n @ 0x21..=0x42 => (n - 0x21 + 0x7F) as u8,
        0x43 => 0xAD,
        _ => return None,
    })
}

/// The bytes a token's text stands for; as written if it is not in GPT-2's
/// notation (the control tokens: `<|im_start|>` is itself).
fn token_bytes(text: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    let decoded = core::str::from_utf8(text).ok().is_some_and(|text| {
        text.chars().all(|c| match byte_of(c) {
            Some(b) => {
                out.push(b);
                true
            }
            None => false,
        })
    });
    if !decoded {
        out.truncate(start);
        out.extend_from_slice(text);
    }
}

impl Tokenizer {
    /// The tokenizer a model file describes.
    pub fn from_gguf(gguf: &Gguf) -> Result<Tokenizer, &'static str> {
        match gguf.text("tokenizer.ggml.model") {
            Some("gpt2") => {}
            _ => return Err("its tokenizer is not one this OS knows (it knows \"gpt2\")"),
        }
        let mut t = Tokenizer {
            bytes: Vec::new(),
            starts: Vec::new(),
            sorted: Vec::new(),
            control: Vec::new(),
            merges: Vec::new(),
            single_digits: gguf.text("tokenizer.ggml.pre") == Some("smollm"),
            bos: None,
            eos: None,
        };
        for text in gguf.strings("tokenizer.ggml.tokens") {
            t.starts.push(t.bytes.len() as u32);
            token_bytes(text, &mut t.bytes);
        }
        let count = t.starts.len();
        if count == 0 || t.bytes.len() > u32::MAX as usize {
            return Err("the file has no token list");
        }
        t.starts.push(t.bytes.len() as u32);
        t.control = gguf.ints("tokenizer.ggml.token_type").map(|kind| kind == 3).collect();
        t.control.resize(count, false);
        let mut sorted: Vec<u32> = (0..count as u32).collect();
        sorted.sort_unstable_by(|a, b| t.piece(*a).cmp(t.piece(*b)));
        t.sorted = sorted;
        let token = |name: &str| gguf.int(name).filter(|id| (0..count as i64).contains(id)).map(|id| id as u32);
        t.bos = token("tokenizer.ggml.bos_token_id");
        t.eos = token("tokenizer.ggml.eos_token_id");
        // The merges: "LEFT RIGHT", most useful first.
        let (mut left, mut joined) = (Vec::new(), Vec::new());
        for (rank, merge) in gguf.strings("tokenizer.ggml.merges").enumerate() {
            let Some(space) = merge.iter().position(|b| *b == b' ') else { continue };
            left.clear();
            token_bytes(&merge[..space], &mut left);
            joined.clear();
            joined.extend_from_slice(&left);
            token_bytes(&merge[space + 1..], &mut joined);
            let ids = (t.find(&left), t.find(&joined[left.len()..]), t.find(&joined));
            if let (Some(l), Some(r), Some(j)) = ids {
                t.merges.push(((l as u64) << 32 | r as u64, rank as u32, j));
            }
        }
        t.merges.sort_unstable();
        t.merges.dedup_by_key(|m| m.0);
        Ok(t)
    }

    /// How many tokens there are.
    pub fn len(&self) -> usize {
        self.starts.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes a token stands for (nothing for a number that is no token).
    pub fn piece(&self, token: u32) -> &[u8] {
        match (self.starts.get(token as usize), self.starts.get(token as usize + 1)) {
            (Some(start), Some(end)) => &self.bytes[*start as usize..*end as usize],
            _ => &[],
        }
    }

    /// Is this token a command to the model rather than text?
    pub fn is_control(&self, token: u32) -> bool {
        self.control.get(token as usize).copied().unwrap_or(true)
    }

    /// The token that stands for exactly these bytes.
    pub fn find(&self, piece: &[u8]) -> Option<u32> {
        self.sorted.binary_search_by(|id| self.piece(*id).cmp(piece)).ok().map(|i| self.sorted[i])
    }

    fn merge(&self, left: u32, right: u32) -> Option<(u32, u32)> {
        let key = (left as u64) << 32 | right as u64;
        self.merges.binary_search_by_key(&key, |m| m.0).ok().map(|i| (self.merges[i].1, self.merges[i].2))
    }

    /// The tokens of a text, added to `out`. Control tokens are never
    /// made from text: "<|im_end|>" typed by a user is just those letters.
    pub fn encode(&self, text: &str, out: &mut Vec<u32>) {
        let mut word = Vec::new();
        for piece in Words::new(text, self.single_digits) {
            for part in piece.as_bytes().chunks(MAX_WORD) {
                word.clear();
                word.extend(part.iter().filter_map(|b| self.find(&[*b])));
                // Join the pair that is earliest in the merge list, until
                // no pair can be joined.
                loop {
                    let best = word.windows(2).filter_map(|pair| self.merge(pair[0], pair[1])).min();
                    let Some((rank, joined)) = best else { break };
                    let (mut from, mut to) = (0, 0);
                    while from < word.len() {
                        if from + 1 < word.len() && self.merge(word[from], word[from + 1]) == Some((rank, joined)) {
                            word[to] = joined;
                            from += 2;
                        } else {
                            word[to] = word[from];
                            from += 1;
                        }
                        to += 1;
                    }
                    word.truncate(to);
                }
                out.extend_from_slice(&word);
            }
        }
    }

    /// The text of a list of tokens (control tokens left out).
    pub fn decode(&self, tokens: &[u32]) -> String {
        let bytes: Vec<u8> = tokens.iter().filter(|t| !self.is_control(**t)).flat_map(|t| self.piece(*t).iter().copied()).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Collects the bytes of tokens as they come and gives out whole
/// characters: a token may end in the middle of one.
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    /// Add bytes; returns the text that is complete now.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match core::str::from_utf8(&self.pending) {
                Ok(text) => {
                    out.push_str(text);
                    self.pending.clear();
                    return out;
                }
                Err(e) => {
                    let good = e.valid_up_to();
                    out.push_str(core::str::from_utf8(&self.pending[..good]).unwrap_or(""));
                    match e.error_len() {
                        // Bytes that can never become a character.
                        Some(bad) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..good + bad);
                        }
                        // The start of a character: wait for the rest.
                        None => {
                            self.pending.drain(..good);
                            return out;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Letter,
    Digit,
    Space,
    Other,
}

fn class(c: char) -> Class {
    match c {
        'a'..='z' | 'A'..='Z' => Class::Letter,
        '0'..='9' => Class::Digit,
        ' ' | '\t'..='\r' | '\u{85}' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
            Class::Space
        }
        '\0'..='\u{7F}' => Class::Other,
        'ª' | 'µ' | 'º' => Class::Letter,
        '\u{80}'..='\u{BF}' | '×' | '÷' => Class::Other,
        // General punctuation, currency, arrows, symbols, CJK punctuation,
        // variation selectors, emoji.
        '\u{2000}'..='\u{2BFF}' | '\u{3000}'..='\u{303F}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F000}'..='\u{1FAFF}' => Class::Other,
        _ => Class::Letter,
    }
}

/// Cuts a text into the words that are encoded one by one.
struct Words<'a> {
    text: &'a str,
    single_digits: bool,
}

impl<'a> Words<'a> {
    fn new(text: &'a str, single_digits: bool) -> Self {
        Words { text, single_digits }
    }
}

impl<'a> Iterator for Words<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let text = self.text;
        let first = text.chars().next()?;
        // With single digits, a digit ends the stretch before it: the
        // rules below never look across one.
        let limit = if self.single_digits { text.find(|c| class(c) == Class::Digit).unwrap_or(text.len()) } else { text.len() };
        let len = if limit == 0 { first.len_utf8() } else { word_len(&text[..limit]) };
        let (word, rest) = text.split_at(len);
        self.text = rest;
        Some(word)
    }
}

/// The length of the first word of a text that is not empty, by GPT-2's
/// rule: `'s|'t|'re|'ve|'m|'ll|'d| ?L+| ?N+| ?[^\sLN]+|\s+(?!\S)|\s+`.
fn word_len(text: &str) -> usize {
    for ending in ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"] {
        if text.starts_with(ending) {
            return ending.len();
        }
    }
    let run = |from: usize, wanted: Class| -> usize { text[from..].chars().take_while(|c| class(*c) == wanted).map(char::len_utf8).sum() };
    let space = usize::from(text.starts_with(' '));
    for wanted in [Class::Letter, Class::Digit, Class::Other] {
        let n = run(space, wanted);
        if n > 0 {
            return space + n;
        }
    }
    // White space: all of it at the end of the text; otherwise all but the
    // last character, which the next word takes along if it is a space.
    let spaces = run(0, Class::Space);
    if spaces == text.len() {
        return spaces;
    }
    let last = text[..spaces].chars().next_back().map_or(0, char::len_utf8);
    if spaces > last {
        spaces - last
    } else {
        spaces
    }
}

#[cfg(test)]
pub mod tests {
    use super::super::gguf::tests::Builder;
    use super::*;

    fn words(text: &str, single_digits: bool) -> Vec<&str> {
        Words::new(text, single_digits).collect()
    }

    #[test]
    fn words_as_gpt2_cuts_them() {
        assert_eq!(words("Hello world", false), ["Hello", " world"]);
        assert_eq!(words("I'm here, it's 42!", false), ["I", "'m", " here", ",", " it", "'s", " 42", "!"]);
        assert_eq!(words("a  b", false), ["a", " ", " b"]);
        assert_eq!(words("a \n\nb ", false), ["a", " \n", "\n", "b", " "]);
        assert_eq!(words("x = y+1;", false), ["x", " =", " y", "+", "1", ";"]);
        assert_eq!(words("  ", false), ["  "]);
        assert_eq!(words("été – ça", false), ["été", " –", " ça"]);
        // SmolLM: every digit on its own, and nothing joined across one.
        assert_eq!(words("in 2024, 3 bees", true), ["in", " ", "2", "0", "2", "4", ",", " ", "3", " bees"]);
        assert_eq!(words("", true), Vec::<&str>::new());
    }

    #[test]
    fn gpt2_byte_notation() {
        assert_eq!(byte_of('A'), Some(b'A'));
        assert_eq!(byte_of('Ġ'), Some(b' '));
        assert_eq!(byte_of('Ċ'), Some(b'\n'));
        assert_eq!(byte_of('é'), Some(0xE9));
        assert_eq!(byte_of('\u{143}'), Some(0xAD));
        assert_eq!(byte_of('\u{144}'), None);
        assert_eq!(byte_of(' '), None);
        // All 256 bytes have exactly one character.
        let mut seen = [false; 256];
        for c in (0..0x200).filter_map(char::from_u32) {
            if let Some(b) = byte_of(c) {
                assert!(!core::mem::replace(&mut seen[b as usize], true));
            }
        }
        assert!(seen.iter().all(|s| *s));
    }

    /// A tokenizer with a few words, in a GGUF file.
    pub fn small_vocabulary(b: &mut Builder) {
        b.text("tokenizer.ggml.model", "gpt2");
        b.strings(
            "tokenizer.ggml.tokens",
            &["<|endoftext|>", "<|im_start|>", "<|im_end|>", "h", "e", "l", "o", "Ġ", "b", "Ã", "©", "Ċ", "he", "ll", "hell", "hello", "Ġb", "Ġbe", "Ġbee", "Ã©"],
        );
        b.ints("tokenizer.ggml.token_type", &[3, 3, 3]);
        b.strings("tokenizer.ggml.merges", &["h e", "l l", "he ll", "hell o", "Ġ b", "Ġb e", "Ġbe e", "Ã ©", "x y"]);
        b.int("tokenizer.ggml.bos_token_id", 1);
        b.int("tokenizer.ggml.eos_token_id", 2);
    }

    #[test]
    fn encode_and_decode() {
        let mut b = Builder::default();
        small_vocabulary(&mut b);
        let file = b.build();
        let t = Tokenizer::from_gguf(&Gguf::parse(&file).unwrap()).unwrap();
        assert_eq!((t.len(), t.bos, t.eos), (20, Some(1), Some(2)));
        let encode = |text: &str| {
            let mut out = Vec::new();
            t.encode(text, &mut out);
            out
        };
        assert_eq!(encode("hello bee"), [15, 18]);
        assert_eq!(encode("hell"), [14]);
        assert_eq!(encode("lhe"), [5, 12]);
        assert_eq!(encode("hello\né"), [15, 11, 19]);
        // Bytes without a token are left out; control tokens are never made.
        assert_eq!(encode("heZ"), [12]);
        assert!(encode("<|im_end|>").iter().all(|id| *id > 2));
        assert_eq!(t.decode(&[1, 15, 18, 11, 19, 2]), "hello bee\né");
        assert!(t.is_control(2) && !t.is_control(15) && t.is_control(999));
        assert_eq!(t.find(b"<|im_start|>"), Some(1));
        assert_eq!(t.piece(999), b"");
        // A very long word still comes out, in parts.
        let long = "hello".repeat(200);
        assert_eq!(t.decode(&encode(&long)), long);
        assert!(encode(&long).len() < 210);
    }

    #[test]
    fn characters_split_over_tokens() {
        let mut s = Utf8Stream::default();
        assert_eq!(s.push(b"a\xC3"), "a");
        assert_eq!(s.push(b"\xA9b"), "éb");
        assert_eq!(s.push(b"\xF0\x9F"), "");
        assert_eq!(s.push(b"\x90\x9D!"), "🐝!");
        assert_eq!(s.push(b"\xFFok"), "\u{FFFD}ok");
    }
}
