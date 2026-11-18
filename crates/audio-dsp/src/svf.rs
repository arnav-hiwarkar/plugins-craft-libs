use core::f64::consts::PI;

use crate::biquad::Design;
use crate::util::flush;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SvfMode {
    LowPass,
    HighPass,
    BandPass,
    Notch,
    AllPass,
    Peak,
    LowShelf,
    HighShelf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SvfCoeffs {
    a1: f32,
    a2: f32,
    a3: f32,
    m0: f32,
    m1: f32,
    m2: f32,
}

impl SvfCoeffs {
    pub fn design(mode: SvfMode, freq: f32, q: f32, gain_db: f32, sample_rate: f32) -> SvfCoeffs {
        let Design { sr, freq, q, gain_db } = Design::sanitize(freq, q, gain_db, sample_rate);
        let a = libm::pow(10.0, gain_db / 40.0);
        let g = libm::tan(PI * freq / sr);
        let k = 1.0 / q;
        let (g, k, m0, m1, m2) = match mode {
            SvfMode::LowPass => (g, k, 0.0, 0.0, 1.0),
            SvfMode::HighPass => (g, k, 1.0, -k, -1.0),
            SvfMode::BandPass => (g, k, 0.0, k, 0.0),
            SvfMode::Notch => (g, k, 1.0, -k, 0.0),
            SvfMode::AllPass => (g, k, 1.0, -2.0 * k, 0.0),
            SvfMode::Peak => {
                let k = 1.0 / (q * a);
                (g, k, 1.0, k * (a * a - 1.0), 0.0)
            }
            SvfMode::LowShelf => (g / libm::sqrt(a), k, 1.0, k * (a - 1.0), a * a - 1.0),
            SvfMode::HighShelf => (g * libm::sqrt(a), k, a * a, k * (1.0 - a) * a, 1.0 - a * a),
        };
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let c = SvfCoeffs { a1: a1 as f32, a2: a2 as f32, a3: a3 as f32, m0: m0 as f32, m1: m1 as f32, m2: m2 as f32 };
        if [c.a1, c.a2, c.a3, c.m0, c.m1, c.m2].iter().all(|v| v.is_finite()) { c } else { SvfCoeffs::IDENTITY }
    }

    const IDENTITY: SvfCoeffs = SvfCoeffs { a1: 1.0, a2: 0.0, a3: 0.0, m0: 1.0, m1: 0.0, m2: 0.0 };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Svf {
    coeffs: SvfCoeffs,
    ic1: f32,
    ic2: f32,
}

impl Svf {
    pub fn new(coeffs: SvfCoeffs) -> Svf {
        Svf { coeffs, ic1: 0.0, ic2: 0.0 }
    }

    pub fn set(&mut self, mode: SvfMode, freq: f32, q: f32, gain_db: f32, sample_rate: f32) {
        self.coeffs = SvfCoeffs::design(mode, freq, q, gain_db, sample_rate);
    }

    pub fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }

    #[inline]
    pub fn process_sample(&mut self, x: f32) -> f32 {
        let c = &self.coeffs;
        let v3 = x - self.ic2;
        let v1 = c.a1 * self.ic1 + c.a2 * v3;
        let v2 = self.ic2 + c.a2 * self.ic1 + c.a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        let y = c.m0 * x + c.m1 * v1 + c.m2 * v2;
        if y.is_finite() {
            y
        } else {
            self.reset();
            0.0
        }
    }

    pub fn process_block(&mut self, buf: &mut [f32]) {
        for s in buf {
            *s = self.process_sample(*s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biquad::{Biquad, FilterType};

    #[test]
    fn svf_matches_biquad_impulse() {
        let pairs = [
            (SvfMode::LowPass, FilterType::LowPass),
            (SvfMode::HighPass, FilterType::HighPass),
            (SvfMode::BandPass, FilterType::BandPass),
            (SvfMode::Notch, FilterType::Notch),
            (SvfMode::AllPass, FilterType::AllPass),
            (SvfMode::Peak, FilterType::Peak),
            (SvfMode::LowShelf, FilterType::LowShelf),
            (SvfMode::HighShelf, FilterType::HighShelf),
        ];
        for (mode, kind) in pairs {
            for gain in [6.0, -6.0] {
                let mut s = Svf::new(SvfCoeffs::design(mode, 1000.0, 0.7, gain, 48_000.0));
                let mut b = Biquad::design(kind, 1000.0, 0.7, gain, 48_000.0);
                for n in 0..512 {
                    let x = if n == 0 { 1.0 } else { 0.0 };
                    let (ys, yb) = (s.process_sample(x), b.process_sample(x));
                    assert!((ys - yb).abs() < 1e-4, "{mode:?} {gain} n {n}: {ys} vs {yb}");
                }
            }
        }
    }

    #[test]
    fn svf_hostile_inputs() {
        let mut s = Svf::new(SvfCoeffs::design(SvfMode::Peak, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN));
        assert!(s.process_sample(1.0).is_finite());
        assert_eq!(s.process_sample(f32::NAN), 0.0);
        s.set(SvfMode::LowShelf, f32::INFINITY, 0.0, 1.0e9, -1.0);
        assert!(s.process_sample(0.5).is_finite());
    }
}
