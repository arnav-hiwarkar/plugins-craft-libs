use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

const HALF: usize = 24;
const TAPS: usize = HALF / 2;
const RING: usize = 64;
const MASK: usize = RING - 1;
const KAISER_BETA: f64 = 8.0;
const MAX_BLOCK: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Factor {
    X2,
    X4,
    X8,
}

impl Factor {
    fn stages(self) -> usize {
        match self {
            Factor::X2 => 1,
            Factor::X4 => 2,
            Factor::X8 => 3,
        }
    }
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..40 {
        let t = x / (2.0 * k as f64);
        term *= t * t;
        sum += term;
    }
    sum
}

fn odd_taps() -> [f32; TAPS * 2] {
    let n = (2 * HALF) as f64;
    let mut taps = [0.0f32; TAPS * 2];
    for (j, t) in taps.iter_mut().enumerate() {
        let i = 2 * j + 1;
        let off = i as f64 - HALF as f64;
        let sinc = libm::sin(PI * 0.5 * off) / (PI * off);
        let r = 2.0 * i as f64 / n - 1.0;
        let w = bessel_i0(KAISER_BETA * libm::sqrt((1.0 - r * r).max(0.0))) / bessel_i0(KAISER_BETA);
        *t = (sinc * w) as f32;
    }
    let sum: f32 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t *= 0.5 / sum);
    taps
}

#[inline]
fn at(ring: &[f32; RING], i: usize) -> f32 {
    ring.get(i & MASK).copied().unwrap_or(0.0)
}

#[derive(Debug, Clone)]
struct HalfBand {
    taps: [f32; TAPS * 2],
    up: [f32; RING],
    up_pos: usize,
    down: [f32; RING],
    down_pos: usize,
}

impl HalfBand {
    fn new() -> HalfBand {
        HalfBand { taps: odd_taps(), up: [0.0; RING], up_pos: 0, down: [0.0; RING], down_pos: 0 }
    }

    fn reset(&mut self) {
        self.up = [0.0; RING];
        self.down = [0.0; RING];
    }

    fn up(&mut self, input: &[f32], out: &mut [f32]) {
        for (x, pair) in input.iter().zip(out.chunks_exact_mut(2)) {
            self.up_pos = (self.up_pos + 1) & MASK;
            if let Some(s) = self.up.get_mut(self.up_pos) {
                *s = *x;
            }
            let mut odd = 0.0;
            for (j, t) in self.taps.iter().enumerate() {
                odd += t * at(&self.up, self.up_pos.wrapping_sub(j));
            }
            if let [even, o] = pair {
                *even = at(&self.up, self.up_pos.wrapping_sub(TAPS));
                *o = 2.0 * odd;
            }
        }
    }

    fn down(&mut self, buf: &mut [f32], frames: usize) {
        for m in 0..frames {
            let (Some(&a), Some(&b)) = (buf.get(2 * m), buf.get(2 * m + 1)) else { return };
            self.down_pos = (self.down_pos + 1) & MASK;
            if let Some(s) = self.down.get_mut(self.down_pos) {
                *s = a;
            }
            let mut y = 0.5 * at(&self.down, self.down_pos.wrapping_sub(HALF));
            for (j, t) in self.taps.iter().enumerate() {
                y += t * at(&self.down, self.down_pos.wrapping_sub(2 * j + 1));
            }
            self.down_pos = (self.down_pos + 1) & MASK;
            if let Some(s) = self.down.get_mut(self.down_pos) {
                *s = b;
            }
            if let Some(o) = buf.get_mut(m) {
                *o = y;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Oversampler {
    stages: Vec<HalfBand>,
    max_block: usize,
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Oversampler {
    pub fn new(factor: Factor, max_block: usize) -> Oversampler {
        let max_block = max_block.clamp(1, MAX_BLOCK);
        Oversampler { stages: vec![HalfBand::new(); factor.stages()], max_block, a: vec![0.0; max_block * 8], b: vec![0.0; max_block * 8] }
    }

    pub fn factor(&self) -> usize {
        1 << self.stages.len()
    }

    pub fn latency(&self) -> usize {
        (0..self.stages.len()).map(|k| HALF >> k).sum()
    }

    pub fn reset(&mut self) {
        self.stages.iter_mut().for_each(HalfBand::reset);
    }

    pub fn process(&mut self, block: &mut [f32], mut f: impl FnMut(&mut [f32])) {
        for chunk in block.chunks_mut(self.max_block) {
            self.run(chunk, &mut f);
        }
    }

    fn run(&mut self, chunk: &mut [f32], f: &mut impl FnMut(&mut [f32])) {
        let n = chunk.len();
        let Some(head) = self.a.get_mut(..n) else { return };
        head.copy_from_slice(chunk);
        let mut len = n;
        for stage in &mut self.stages {
            let (Some(src), Some(dst)) = (self.a.get(..len), self.b.get_mut(..2 * len)) else { return };
            stage.up(src, dst);
            core::mem::swap(&mut self.a, &mut self.b);
            len *= 2;
        }
        if let Some(high) = self.a.get_mut(..len) {
            f(high);
        }
        for stage in self.stages.iter_mut().rev() {
            len /= 2;
            stage.down(&mut self.a, len);
        }
        if let Some(out) = self.a.get(..n) {
            chunk.copy_from_slice(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fft::Spectrum;
    use core::f64::consts::TAU;

    fn sine(freq: f64, sr: f64, amp: f64, len: usize) -> Vec<f32> {
        (0..len).map(|i| (amp * (TAU * freq * i as f64 / sr).sin()) as f32).collect()
    }

    #[test]
    fn latency_is_exact() {
        for (factor, latency) in [(Factor::X2, 24), (Factor::X4, 36), (Factor::X8, 42)] {
            let mut o = Oversampler::new(factor, 128);
            assert_eq!(o.latency(), latency);
            let input = sine(1000.0, 48_000.0, 0.5, 4096);
            let mut out = input.clone();
            for block in out.chunks_mut(128) {
                o.process(block, |_| {});
            }
            for n in 1024..4096 {
                assert!((out[n] - input[n - latency]).abs() < 1e-3, "{factor:?} n {n}: {} vs {}", out[n], input[n - latency]);
            }
        }
    }

    #[test]
    fn up_images_are_70_db_down() {
        let mut o = Oversampler::new(Factor::X2, 512);
        let mut x = sine(18_000.0, 48_000.0, 0.5, 16_384);
        let mut high = Vec::new();
        o.process(&mut x, |b| high.extend_from_slice(b));
        let mut s = Spectrum::new(14);
        let m = s.analyze(&high[8192..]);
        let (k18, k30) = (18_000 * 16_384 / 96_000, 30_000 * 16_384 / 96_000);
        assert!(m[k30] <= m[k18] - 70.0, "18 kHz {} dB, 30 kHz {} dB", m[k18], m[k30]);
    }

    #[test]
    fn down_aliases_are_70_db_down() {
        let mut o = Oversampler::new(Factor::X2, 512);
        let tone = sine(30_000.0, 96_000.0, 0.5, 32_768);
        let mut at = 0;
        let mut x = vec![0.0f32; 16_384];
        o.process(&mut x, |b| {
            for (s, t) in b.iter_mut().zip(&tone[at..]) {
                *s += t;
            }
            at += b.len();
        });
        let tail = &x[4096..];
        let rms = (tail.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / tail.len() as f64).sqrt();
        let db = 20.0 * rms.log10();
        assert!(db < -70.0, "{db}");
    }
}
