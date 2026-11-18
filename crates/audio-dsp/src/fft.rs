use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::TAU;

use crate::gain_to_db;

pub const MAX_ORDER: u32 = 18;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Complex {
    pub re: f32,
    pub im: f32,
}

impl Complex {
    pub fn norm(self) -> f32 {
        libm::sqrtf(self.re * self.re + self.im * self.im)
    }
}

#[derive(Debug, Clone)]
pub struct Fft {
    twiddles: Vec<Complex>,
    swaps: Vec<(u32, u32)>,
    len: usize,
}

impl Fft {
    pub fn new(order: u32) -> Fft {
        let order = order.clamp(1, MAX_ORDER);
        let len = 1usize << order;
        let twiddles = (0..len / 2)
            .map(|k| {
                let a = -TAU * k as f64 / len as f64;
                Complex { re: libm::cos(a) as f32, im: libm::sin(a) as f32 }
            })
            .collect();
        let swaps = (0..len as u32).map(|i| (i, i.reverse_bits() >> (32 - order))).filter(|(i, j)| i < j).collect();
        Fft { twiddles, swaps, len }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn forward(&self, data: &mut [Complex]) {
        self.run(data, false);
    }

    pub fn inverse(&self, data: &mut [Complex]) {
        if data.len() != self.len {
            return;
        }
        self.run(data, true);
        let scale = 1.0 / self.len as f32;
        for c in data {
            c.re *= scale;
            c.im *= scale;
        }
    }

    fn run(&self, data: &mut [Complex], inverse: bool) {
        if data.len() != self.len {
            return;
        }
        for &(i, j) in &self.swaps {
            data.swap(i as usize, j as usize);
        }
        let mut size = 2;
        while size <= self.len {
            let half = size / 2;
            let step = self.len / size;
            for chunk in data.chunks_exact_mut(size) {
                let (lo, hi) = chunk.split_at_mut(half);
                for ((a, b), w) in lo.iter_mut().zip(hi.iter_mut()).zip(self.twiddles.iter().step_by(step)) {
                    let wi = if inverse { -w.im } else { w.im };
                    let t = Complex { re: b.re * w.re - b.im * wi, im: b.re * wi + b.im * w.re };
                    *b = Complex { re: a.re - t.re, im: a.im - t.im };
                    *a = Complex { re: a.re + t.re, im: a.im + t.im };
                }
            }
            size *= 2;
        }
    }
}

#[derive(Debug, Clone)]
pub struct Spectrum {
    fft: Fft,
    window: Vec<f32>,
    buf: Vec<Complex>,
    out: Vec<f32>,
}

impl Spectrum {
    pub fn new(order: u32) -> Spectrum {
        let fft = Fft::new(order);
        let n = fft.len();
        let window = (0..n).map(|i| (0.5 - 0.5 * libm::cos(TAU * i as f64 / n as f64)) as f32).collect();
        Spectrum { buf: vec![Complex::default(); n], out: vec![0.0; n / 2 + 1], window, fft }
    }

    pub fn bins(&self) -> usize {
        self.out.len()
    }

    pub fn analyze(&mut self, samples: &[f32]) -> &[f32] {
        let mut input = samples.iter().copied();
        for (c, w) in self.buf.iter_mut().zip(&self.window) {
            let x = input.next().filter(|v| v.is_finite()).unwrap_or(0.0);
            *c = Complex { re: x * w, im: 0.0 };
        }
        self.fft.forward(&mut self.buf);
        let scale = 2.0 / (self.fft.len() as f32 * 0.5);
        for (o, c) in self.out.iter_mut().zip(&self.buf) {
            *o = gain_to_db(c.norm() * scale);
        }
        &self.out
    }
}

pub fn bin_hz(k: usize, len: usize, sample_rate: f32) -> f32 {
    if len == 0 { 0.0 } else { k as f32 * sample_rate / len as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize) -> Vec<Complex> {
        let mut x = 0x2545_F491u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                Complex { re: if x & 1 == 0 { 1.0 } else { -1.0 }, im: if x & 2 == 0 { 1.0 } else { -1.0 } }
            })
            .collect()
    }

    #[test]
    fn forward_matches_naive_dft() {
        let fft = Fft::new(10);
        let input = noise(1024);
        let mut out = input.clone();
        fft.forward(&mut out);
        let mut worst = 0.0f64;
        for (k, got) in out.iter().enumerate() {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (n, x) in input.iter().enumerate() {
                let a = -TAU * ((k * n) % 1024) as f64 / 1024.0;
                re += f64::from(x.re) * a.cos() - f64::from(x.im) * a.sin();
                im += f64::from(x.re) * a.sin() + f64::from(x.im) * a.cos();
            }
            worst = worst.max((f64::from(got.re) - re).hypot(f64::from(got.im) - im));
        }
        assert!(worst < 0.01, "{worst}");
    }

    #[test]
    fn inverse_restores_input() {
        let fft = Fft::new(10);
        let input = noise(1024);
        let mut x = input.clone();
        fft.forward(&mut x);
        fft.inverse(&mut x);
        for (a, b) in x.iter().zip(&input) {
            assert!((a.re - b.re).abs() < 1e-5 && (a.im - b.im).abs() < 1e-5, "{a:?} {b:?}");
        }
        let mut short = vec![Complex { re: 1.0, im: 0.0 }; 3];
        fft.forward(&mut short);
        assert_eq!(short, vec![Complex { re: 1.0, im: 0.0 }; 3]);
    }

    #[test]
    fn sine_peak_near_zero_db() {
        let sr = 48_000.0;
        let mut s = Spectrum::new(12);
        assert_eq!(s.bins(), 2049);
        let f = f64::from(bin_hz(100, 4096, sr));
        let x: Vec<f32> = (0..4096).map(|i| (TAU * f * i as f64 / 48_000.0).sin() as f32).collect();
        let m = s.analyze(&x);
        assert!(m[100].abs() < 0.1, "{}", m[100]);
        assert_eq!(Fft::new(99).len(), 1 << 18);
        assert_eq!(Fft::new(0).len(), 2);
    }
}
