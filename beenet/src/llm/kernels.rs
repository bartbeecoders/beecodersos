//! The model's arithmetic: a handful of loops over many numbers.
//!
//! Each exists three times: in plain Rust (the reference: slow in the kernel,
//! where the compiler has no hardware floating point, but right everywhere),
//! and twice in assembly (kernels.s): for SSE2, which every 64-bit processor
//! has, and for AVX2 with FMA where the hot loops gain most. The caller picks
//! a [`Level`] the processor supports *and the operating system switched on*
//! (the registers must be enabled in CR4 / XCR0 first).
//!
//! Every function checks its lengths and then trusts them: the assembly
//! reads and writes exactly what the slices hold.

/// Block layout of GGUF's Q8_0 weights: a 16-bit scale, then 32 signed bytes.
pub const Q8_BLOCK: usize = 34;
/// Weights in one Q8_0 block.
pub const Q8_WEIGHTS: usize = 32;

/// How the arithmetic is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Plain Rust, no special registers.
    Plain,
    /// SSE2 assembly: four numbers at once.
    Sse2,
    /// AVX2 + FMA assembly for the big loops: eight at once.
    Avx2,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Plain => "plain",
            Level::Sse2 => "sse2",
            Level::Avx2 => "avx2",
        }
    }

    /// Without the assembly (another processor family), everything is plain.
    fn usable(self) -> Level {
        if cfg!(target_arch = "x86_64") {
            self
        } else {
            Level::Plain
        }
    }
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(include_str!("kernels.s"));

#[cfg(target_arch = "x86_64")]
extern "C" {
    fn bee_llm_matvec_q8_sse2(y: *mut f32, w: *const u8, scales: *const f32, x: *const f32, rows: usize, blocks: usize);
    fn bee_llm_matvec_q8_avx2(y: *mut f32, w: *const u8, scales: *const f32, x: *const f32, rows: usize, blocks: usize);
    fn bee_llm_matvec_f32_sse2(y: *mut f32, w: *const f32, x: *const f32, rows: usize, n: usize);
    fn bee_llm_matvec_f32_avx2(y: *mut f32, w: *const f32, x: *const f32, rows: usize, n: usize);
    fn bee_llm_tmatvec_f32_sse2(y: *mut f32, w: *const f32, p: *const f32, rows: usize, n: usize);
    fn bee_llm_tmatvec_f32_avx2(y: *mut f32, w: *const f32, p: *const f32, rows: usize, n: usize);
    fn bee_llm_softmax_sse2(x: *mut f32, n: usize, scale: *const f32);
    fn bee_llm_rmsnorm_sse2(y: *mut f32, x: *const f32, w: *const f32, n: usize, eps: *const f32);
    fn bee_llm_add_sse2(y: *mut f32, x: *const f32, n: usize);
    fn bee_llm_silu_mul_sse2(y: *mut f32, g: *const f32, u: *const f32, n: usize);
    fn bee_llm_rope_sse2(x: *mut f32, c: *const f32, s: *const f32, n: usize);
}

/// The plain versions, for other processor families (the code below then
/// never asks for the assembly).
#[cfg(not(target_arch = "x86_64"))]
mod missing {
    pub unsafe fn bee_llm_matvec_q8_sse2(_: *mut f32, _: *const u8, _: *const f32, _: *const f32, _: usize, _: usize) {}
    pub unsafe fn bee_llm_matvec_q8_avx2(_: *mut f32, _: *const u8, _: *const f32, _: *const f32, _: usize, _: usize) {}
    pub unsafe fn bee_llm_matvec_f32_sse2(_: *mut f32, _: *const f32, _: *const f32, _: usize, _: usize) {}
    pub unsafe fn bee_llm_matvec_f32_avx2(_: *mut f32, _: *const f32, _: *const f32, _: usize, _: usize) {}
    pub unsafe fn bee_llm_tmatvec_f32_sse2(_: *mut f32, _: *const f32, _: *const f32, _: usize, _: usize) {}
    pub unsafe fn bee_llm_tmatvec_f32_avx2(_: *mut f32, _: *const f32, _: *const f32, _: usize, _: usize) {}
    pub unsafe fn bee_llm_softmax_sse2(_: *mut f32, _: usize, _: *const f32) {}
    pub unsafe fn bee_llm_rmsnorm_sse2(_: *mut f32, _: *const f32, _: *const f32, _: usize, _: *const f32) {}
    pub unsafe fn bee_llm_add_sse2(_: *mut f32, _: *const f32, _: usize) {}
    pub unsafe fn bee_llm_silu_mul_sse2(_: *mut f32, _: *const f32, _: *const f32, _: usize) {}
    pub unsafe fn bee_llm_rope_sse2(_: *mut f32, _: *const f32, _: *const f32, _: usize) {}
}
#[cfg(not(target_arch = "x86_64"))]
use missing::*;

/// `y[r] = sum over row r's blocks b of scales[r][b] * (w[r][b] . x[b])`.
///
/// `w` holds `y.len()` rows of `x.len() / 32` Q8_0 blocks (34 bytes each,
/// the scale in the first two is not read: `scales` has it as a float).
pub fn matvec_q8(level: Level, y: &mut [f32], w: &[u8], scales: &[f32], x: &[f32]) {
    let blocks = x.len() / Q8_WEIGHTS;
    assert!(x.len() % Q8_WEIGHTS == 0 && w.len() == y.len() * blocks * Q8_BLOCK && scales.len() == y.len() * blocks);
    if y.is_empty() || blocks == 0 {
        return y.fill(0.0);
    }
    // SAFETY: the lengths were checked against what the loops read and write.
    match level.usable() {
        Level::Avx2 => unsafe { bee_llm_matvec_q8_avx2(y.as_mut_ptr(), w.as_ptr(), scales.as_ptr(), x.as_ptr(), y.len(), blocks) },
        Level::Sse2 => unsafe { bee_llm_matvec_q8_sse2(y.as_mut_ptr(), w.as_ptr(), scales.as_ptr(), x.as_ptr(), y.len(), blocks) },
        Level::Plain => {
            for (r, out) in y.iter_mut().enumerate() {
                let mut total = 0.0f32;
                for b in 0..blocks {
                    let block = &w[(r * blocks + b) * Q8_BLOCK + 2..][..Q8_WEIGHTS];
                    let xs = &x[b * Q8_WEIGHTS..][..Q8_WEIGHTS];
                    let sum: f32 = block.iter().zip(xs).map(|(q, x)| (*q as i8) as f32 * x).sum();
                    total += sum * scales[r * blocks + b];
                }
                *out = total;
            }
        }
    }
}

/// `y[r] = w[r] . x`: `w` holds `y.len()` rows of `x.len()` numbers
/// (`x.len()` a multiple of 8).
pub fn matvec_f32(level: Level, y: &mut [f32], w: &[f32], x: &[f32]) {
    let n = x.len();
    assert!(n % 8 == 0 && w.len() == y.len() * n);
    if y.is_empty() || n == 0 {
        return y.fill(0.0);
    }
    // SAFETY: the lengths were checked against what the loops read and write.
    match level.usable() {
        Level::Avx2 => unsafe { bee_llm_matvec_f32_avx2(y.as_mut_ptr(), w.as_ptr(), x.as_ptr(), y.len(), n) },
        Level::Sse2 => unsafe { bee_llm_matvec_f32_sse2(y.as_mut_ptr(), w.as_ptr(), x.as_ptr(), y.len(), n) },
        Level::Plain => {
            for (r, out) in y.iter_mut().enumerate() {
                *out = w[r * n..][..n].iter().zip(x).map(|(a, b)| a * b).sum();
            }
        }
    }
}

/// `y = sum over r of p[r] * w[r]`: `w` holds `p.len()` rows of `y.len()`
/// numbers (`y.len()` a multiple of 8, and not 0).
pub fn tmatvec_f32(level: Level, y: &mut [f32], w: &[f32], p: &[f32]) {
    let n = y.len();
    assert!(n % 8 == 0 && n > 0 && w.len() == p.len() * n);
    // SAFETY: the lengths were checked against what the loops read and write.
    match level.usable() {
        Level::Avx2 => unsafe { bee_llm_tmatvec_f32_avx2(y.as_mut_ptr(), w.as_ptr(), p.as_ptr(), p.len(), n) },
        Level::Sse2 => unsafe { bee_llm_tmatvec_f32_sse2(y.as_mut_ptr(), w.as_ptr(), p.as_ptr(), p.len(), n) },
        Level::Plain => {
            y.fill(0.0);
            for (r, p) in p.iter().enumerate() {
                for (out, w) in y.iter_mut().zip(&w[r * n..][..n]) {
                    *out += p * w;
                }
            }
        }
    }
}

/// In place: `x[i] = e^((x[i] - max) * scale)`, divided by their sum.
/// `x.len()` must be a multiple of 4 and not 0: fill up with [`NEVER`].
pub fn softmax(level: Level, x: &mut [f32], scale: f32) {
    assert!(x.len() % 4 == 0 && !x.is_empty());
    match level.usable() {
        // SAFETY: the length was checked against what the loop reads and writes.
        Level::Avx2 | Level::Sse2 => unsafe { bee_llm_softmax_sse2(x.as_mut_ptr(), x.len(), &scale) },
        Level::Plain => {
            let max = x.iter().fold(x[0], |m, v| if *v > m { *v } else { m });
            let mut sum = 0.0f32;
            for v in x.iter_mut() {
                *v = exp((*v - max) * scale);
                sum += *v;
            }
            let inverse = 1.0 / sum;
            x.iter_mut().for_each(|v| *v *= inverse);
        }
    }
}

/// A score that [`softmax`] turns into (as good as) zero: for filling up.
pub const NEVER: f32 = -1.0e30;

/// `y[i] = x[i] / sqrt(mean(x^2) + eps) * w[i]` (lengths equal, a multiple
/// of 4, not 0).
pub fn rmsnorm(level: Level, y: &mut [f32], x: &[f32], w: &[f32], eps: f32) {
    let n = y.len();
    assert!(n % 4 == 0 && n > 0 && x.len() == n && w.len() == n);
    match level.usable() {
        // SAFETY: the lengths were checked against what the loop reads and writes.
        Level::Avx2 | Level::Sse2 => unsafe { bee_llm_rmsnorm_sse2(y.as_mut_ptr(), x.as_ptr(), w.as_ptr(), n, &eps) },
        Level::Plain => {
            let mean = x.iter().map(|v| v * v).sum::<f32>() / n as f32 + eps;
            let inverse = (1.0 / sqrt(mean as f64)) as f32;
            for i in 0..n {
                y[i] = x[i] * inverse * w[i];
            }
        }
    }
}

/// `y[i] += x[i]` (lengths equal, a multiple of 4, not 0).
pub fn add(level: Level, y: &mut [f32], x: &[f32]) {
    assert!(y.len() % 4 == 0 && !y.is_empty() && x.len() == y.len());
    match level.usable() {
        // SAFETY: the lengths were checked against what the loop reads and writes.
        Level::Avx2 | Level::Sse2 => unsafe { bee_llm_add_sse2(y.as_mut_ptr(), x.as_ptr(), y.len()) },
        Level::Plain => y.iter_mut().zip(x).for_each(|(y, x)| *y += x),
    }
}

/// In place: `g[i] = silu(g[i]) * u[i]`, silu(g) = g / (1 + e^-g) (lengths
/// equal, a multiple of 4, not 0).
pub fn silu_mul(level: Level, g: &mut [f32], u: &[f32]) {
    let n = g.len();
    assert!(n % 4 == 0 && n > 0 && u.len() == n);
    match level.usable() {
        // SAFETY: the lengths were checked against what the loop reads and
        // writes; it reads each group of four before it writes it.
        Level::Avx2 | Level::Sse2 => unsafe { bee_llm_silu_mul_sse2(g.as_mut_ptr(), g.as_ptr(), u.as_ptr(), n) },
        Level::Plain => {
            for i in 0..n {
                g[i] = g[i] * u[i] / (1.0 + exp(-g[i]));
            }
        }
    }
}

/// Rotate each pair `(x[2i], x[2i+1])`: `x = x * c + swapped(x) * s`, where
/// `c` holds (cos, cos) and `s` holds (-sin, sin) for each pair (lengths
/// equal, a multiple of 4, not 0).
pub fn rope(level: Level, x: &mut [f32], c: &[f32], s: &[f32]) {
    let n = x.len();
    assert!(n % 4 == 0 && n > 0 && c.len() == n && s.len() == n);
    match level.usable() {
        // SAFETY: the lengths were checked against what the loop reads and writes.
        Level::Avx2 | Level::Sse2 => unsafe { bee_llm_rope_sse2(x.as_mut_ptr(), c.as_ptr(), s.as_ptr(), n) },
        Level::Plain => {
            for i in (0..n).step_by(2) {
                let (a, b) = (x[i], x[i + 1]);
                x[i] = a * c[i] + b * s[i];
                x[i + 1] = b * c[i + 1] + a * s[i + 1];
            }
        }
    }
}

// --- the same mathematics in plain Rust (no library has it without an OS) ---

/// e^x, the way the assembly computes it (Cephes): 2^n * e^r.
pub fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.33654, 88.0);
    let scaled = x * core::f32::consts::LOG2_E;
    let n = (scaled + if scaled >= 0.0 { 0.5 } else { -0.5 }) as i32;
    let r = x - n as f32 * 0.693_359_4 - n as f32 * -2.121_944_4e-4;
    let mut p = 1.987_569_1e-4f32;
    for c in [1.398_2e-3, 8.333_452e-3, 4.166_579_6e-2, 1.666_666_5e-1, 5.0e-1] {
        p = p * r + c;
    }
    (p * r * r + r + 1.0) * f32::from_bits(((n + 127) as u32) << 23)
}

/// Square root (Newton's method on the bits' first guess).
pub fn sqrt(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    let mut guess = f64::from_bits((x.to_bits() >> 1) + (1023u64 << 51));
    for _ in 0..6 {
        guess = 0.5 * (guess + x / guess);
    }
    guess
}

/// e^x for the tables made once (64-bit, by its series after halving x ten times).
pub fn exp64(x: f64) -> f64 {
    let small = x / 1024.0;
    let (mut term, mut sum) = (1.0f64, 1.0f64);
    for k in 1..12 {
        term *= small / k as f64;
        sum += term;
    }
    (0..10).fold(sum, |v, _| v * v)
}

/// The natural logarithm of a positive number (64-bit).
pub fn ln64(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    let (mut m, mut twos) = (x, 0i32);
    while m > 1.5 {
        m *= 0.5;
        twos += 1;
    }
    while m < 0.75 {
        m *= 2.0;
        twos -= 1;
    }
    // ln m = 2 atanh((m - 1) / (m + 1)).
    let t = (m - 1.0) / (m + 1.0);
    let (mut power, mut sum) = (t, 0.0f64);
    for k in 0..20 {
        sum += power / (2 * k + 1) as f64;
        power *= t * t;
    }
    2.0 * sum + twos as f64 * core::f64::consts::LN_2
}

/// (cos x, sin x) for an angle between -1 and 1 (64-bit, by their series).
pub fn cos_sin64(x: f64) -> (f64, f64) {
    let (mut cos, mut sin, mut term) = (0.0f64, 0.0f64, 1.0f64);
    for k in 0..22 {
        match k % 4 {
            0 => cos += term,
            1 => sin += term,
            2 => cos -= term,
            _ => sin -= term,
        }
        term *= x / (k + 1) as f64;
    }
    (cos, sin)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random but are the same every run.
    pub fn noise(seed: u64, n: usize, size: f32) -> Vec<f32> {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                ((s >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 2.0 * size
            })
            .collect()
    }

    fn close(a: &[f32], b: &[f32], tolerance: f32) {
        assert_eq!(a.len(), b.len());
        for (i, (a, b)) in a.iter().zip(b).enumerate() {
            assert!((a - b).abs() <= tolerance * (1.0 + b.abs()), "at {i}: {a} against {b}");
        }
    }

    /// The levels this machine can run (the tests run on the build machine).
    fn levels() -> Vec<Level> {
        let mut levels = vec![Level::Sse2];
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
            levels.push(Level::Avx2);
        }
        levels
    }

    #[test]
    fn mathematics() {
        for x in [-80.0f32, -10.0, -1.0, -0.3, 0.0, 0.5, 1.0, 3.0, 20.0, 80.0] {
            let (ours, right) = (exp(x), x.exp());
            assert!((ours - right).abs() <= right * 1e-6, "exp({x}) = {ours}, not {right}");
        }
        assert_eq!(exp(-1000.0), exp(-87.33654));
        for x in [1e-6f64, 0.5, 2.0, 64.0, 1e5, 123456.789] {
            assert!((sqrt(x) - x.sqrt()).abs() <= x.sqrt() * 1e-14);
            assert!((ln64(x) - x.ln()).abs() <= 1e-13 * (1.0 + x.ln().abs()), "ln({x})");
        }
        for x in [-11.6f64, -3.0, -0.1, 0.0, 0.7] {
            assert!((exp64(x) - x.exp()).abs() <= x.exp() * 1e-12, "exp64({x})");
        }
        for x in [-1.0f64, -0.3, 0.0, 1e-5, 0.6, 1.0] {
            let (c, s) = cos_sin64(x);
            assert!((c - x.cos()).abs() < 1e-15 && (s - x.sin()).abs() < 1e-15);
        }
    }

    #[test]
    fn assembly_matches_plain_rust() {
        for level in levels() {
            // Weights in Q8_0 blocks.
            let (rows, blocks) = (7, 3);
            let x = noise(1, blocks * Q8_WEIGHTS, 2.0);
            let w: Vec<u8> = (0..rows * blocks * Q8_BLOCK).map(|i| (i as u32).wrapping_mul(2654435761).to_le_bytes()[3]).collect();
            let scales = noise(2, rows * blocks, 0.01);
            let (mut plain, mut fast) = (vec![0.0; rows], vec![9.0; rows]);
            matvec_q8(Level::Plain, &mut plain, &w, &scales, &x);
            matvec_q8(level, &mut fast, &w, &scales, &x);
            close(&fast, &plain, 1e-5);
            assert!(plain.iter().any(|v| v.abs() > 0.01));

            // Plain weights, both ways.
            let (rows, n) = (5, 24);
            let (w, x, p) = (noise(3, rows * n, 1.0), noise(4, n, 1.0), noise(5, rows, 1.0));
            let (mut plain, mut fast) = (vec![0.0; rows], vec![9.0; rows]);
            matvec_f32(Level::Plain, &mut plain, &w, &x);
            matvec_f32(level, &mut fast, &w, &x);
            close(&fast, &plain, 1e-5);
            let (mut plain, mut fast) = (vec![0.0; n], vec![9.0; n]);
            tmatvec_f32(Level::Plain, &mut plain, &w, &p);
            tmatvec_f32(level, &mut fast, &w, &p);
            close(&fast, &plain, 1e-5);
            tmatvec_f32(level, &mut fast, &[], &[]);
            assert!(fast.iter().all(|v| *v == 0.0));

            // Softmax, with entries that must count for nothing.
            let mut plain = noise(6, 12, 30.0);
            plain[9..].fill(NEVER);
            let mut fast = plain.clone();
            softmax(Level::Plain, &mut plain, 0.125);
            softmax(level, &mut fast, 0.125);
            close(&fast, &plain, 1e-5);
            assert!((fast.iter().sum::<f32>() - 1.0).abs() < 1e-5 && fast[9..].iter().all(|v| *v < 1e-30));

            let (x, w) = (noise(7, 32, 3.0), noise(8, 32, 1.0));
            let (mut plain, mut fast) = (vec![0.0; 32], vec![9.0; 32]);
            rmsnorm(Level::Plain, &mut plain, &x, &w, 1e-5);
            rmsnorm(level, &mut fast, &x, &w, 1e-5);
            close(&fast, &plain, 1e-5);

            let (mut plain, mut fast) = (x.clone(), x.clone());
            add(Level::Plain, &mut plain, &w);
            add(level, &mut fast, &w);
            close(&fast, &plain, 0.0);

            let mut g = noise(9, 32, 12.0);
            g[0] = -200.0;
            g[1] = 200.0;
            let (mut plain, mut fast) = (g.clone(), g.clone());
            silu_mul(Level::Plain, &mut plain, &w);
            silu_mul(level, &mut fast, &w);
            close(&fast, &plain, 1e-5);
            assert!(plain[0].abs() < 1e-20 && (plain[1] - 200.0 * w[1]).abs() < 1e-3);

            // A rotation by known angles.
            let angles = noise(10, 16, 3.0);
            let (mut c, mut s) = (Vec::new(), Vec::new());
            for a in &angles {
                c.extend([a.cos(), a.cos()]);
                s.extend([-a.sin(), a.sin()]);
            }
            let (mut plain, mut fast) = (x.clone(), x.clone());
            rope(Level::Plain, &mut plain, &c, &s);
            rope(level, &mut fast, &c, &s);
            close(&fast, &plain, 1e-5);
            let expected = x[0] * angles[0].cos() - x[1] * angles[0].sin();
            assert!((plain[0] - expected).abs() < 1e-5);
        }
    }
}
