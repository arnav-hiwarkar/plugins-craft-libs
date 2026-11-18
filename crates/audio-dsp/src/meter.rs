use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

use crate::biquad::{Biquad, Coeffs};
use crate::util::{MAX_CHANNELS, sane_sr, time_coef};
use crate::{MIN_DB, gain_to_db};

#[derive(Debug, Clone)]
pub struct PeakMeter {
    sr: f32,
    level_db: f32,
    hold_db: f32,
    hold_left: f32,
    hold_secs: f32,
    release_db_per_sec: f32,
    clipped: bool,
}

impl PeakMeter {
    pub fn new(sample_rate: f32) -> Self {
        Self { sr: sane_sr(sample_rate), level_db: MIN_DB, hold_db: MIN_DB, hold_left: 0.0, hold_secs: 2.0, release_db_per_sec: 20.0, clipped: false }
    }

    pub fn set_release_db_per_sec(&mut self, rate: f32) {
        if rate.is_finite() {
            self.release_db_per_sec = rate.clamp(0.1, 1000.0);
        }
    }

    pub fn set_hold_secs(&mut self, secs: f32) {
        if secs.is_finite() {
            self.hold_secs = secs.clamp(0.0, 60.0);
        }
    }

    pub fn process(&mut self, samples: &[f32]) {
        let peak = samples.iter().filter(|v| v.is_finite()).fold(0.0f32, |m, v| m.max(v.abs()));
        self.feed(peak, samples.len());
    }

    pub fn feed(&mut self, peak: f32, frames: usize) {
        let dt = frames as f32 / self.sr;
        if peak >= 1.0 {
            self.clipped = true;
        }
        let peak_db = gain_to_db(peak);
        let decayed = (self.level_db - self.release_db_per_sec * dt).max(MIN_DB);
        self.level_db = decayed.max(peak_db);
        if peak_db >= self.hold_db {
            self.hold_db = peak_db;
            self.hold_left = self.hold_secs;
        } else if self.hold_left > 0.0 {
            self.hold_left -= dt;
        } else {
            self.hold_db = (self.hold_db - self.release_db_per_sec * dt).max(self.level_db);
        }
    }

    pub fn level_db(&self) -> f32 {
        self.level_db
    }

    pub fn peak_hold_db(&self) -> f32 {
        self.hold_db
    }

    pub fn clipped(&self) -> bool {
        self.clipped
    }

    pub fn reset_clip(&mut self) {
        self.clipped = false;
    }

    pub fn reset(&mut self) {
        self.level_db = MIN_DB;
        self.hold_db = MIN_DB;
        self.hold_left = 0.0;
        self.clipped = false;
    }
}

#[derive(Debug, Clone)]
pub struct RmsMeter {
    sr: f32,
    coef: f32,
    ms: f64,
}

impl RmsMeter {
    pub fn new(sample_rate: f32) -> Self {
        let mut m = Self { sr: sane_sr(sample_rate), coef: 0.0, ms: 0.0 };
        m.set_window_ms(300.0);
        m
    }

    pub fn set_window_ms(&mut self, ms: f32) {
        self.coef = time_coef(if ms.is_finite() { ms.clamp(1.0, 10_000.0) } else { 300.0 }, self.sr);
    }

    pub fn process(&mut self, samples: &[f32]) {
        let k = f64::from(1.0 - self.coef);
        for &x in samples {
            let x = if x.is_finite() { f64::from(x) } else { 0.0 };
            self.ms += (x * x - self.ms) * k;
        }
        if self.ms < 1e-30 {
            self.ms = 0.0;
        }
    }

    pub fn rms_db(&self) -> f32 {
        gain_to_db(libm::sqrt(self.ms) as f32)
    }

    pub fn reset(&mut self) {
        self.ms = 0.0;
    }
}

const SUB_BLOCKS: usize = 30;
const HIST_MIN: f32 = -70.0;
const HIST_STEP: f32 = 0.05;
const HIST_BINS: usize = 1800;
const TP_PHASES: usize = 4;
const TP_TAPS: usize = 12;

#[derive(Debug, Clone)]
pub struct LoudnessMeter {
    sr: f32,
    weights: Vec<f32>,
    filters: Vec<[Biquad; 2]>,
    block_len: usize,
    block_pos: usize,
    block_acc: Vec<f64>,
    sub: [f64; SUB_BLOCKS],
    sub_idx: usize,
    sub_filled: usize,
    hist_count: Vec<u64>,
    hist_energy: Vec<f64>,
    st_count: Vec<u64>,
    st_energy: Vec<f64>,
    tp_coefs: [[f32; TP_PHASES]; TP_TAPS],
    tp_hist: Vec<[f32; 2 * TP_TAPS]>,
    tp_pos: Vec<usize>,
    true_peak: f32,
    max_momentary: f32,
}

fn bin_center(i: usize) -> f32 {
    HIST_MIN + (i as f32 + 0.5) * HIST_STEP
}

fn add_to_histogram(count: &mut [u64], energy: &mut [f64], l: f32, z: f64) {
    if l > HIST_MIN {
        let bin = (((l - HIST_MIN) / HIST_STEP) as usize).min(HIST_BINS - 1);
        if let (Some(c), Some(e)) = (count.get_mut(bin), energy.get_mut(bin)) {
            *c += 1;
            *e += z;
        }
    }
}

fn gated_sums(count: &[u64], energy: &[f64], gate: f32) -> (u64, f64) {
    let (mut n, mut e) = (0u64, 0.0f64);
    for (i, (c, s)) in count.iter().zip(energy).enumerate() {
        if bin_center(i) > gate {
            n += c;
            e += s;
        }
    }
    (n, e)
}

fn lufs(energy: f64) -> f32 {
    if energy <= 1e-20 { MIN_DB } else { (-0.691 + 10.0 * libm::log10(energy)) as f32 }
}

fn k_weighting(sr: f32) -> [Coeffs; 2] {
    let sr = f64::from(sr);
    let prewarp = |f0: f64| libm::tan(PI * f0.min(sr * 0.49) / sr);
    let (f0, g, q) = (1_681.974_450_955_533, 3.999_843_853_973_347, 0.707_175_236_955_419_6);
    let k = prewarp(f0);
    let vh = libm::pow(10.0, g / 20.0);
    let vb = libm::pow(vh, 0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let s1 = Coeffs {
        b0: ((vh + vb * k / q + k * k) / a0) as f32,
        b1: (2.0 * (k * k - vh) / a0) as f32,
        b2: ((vh - vb * k / q + k * k) / a0) as f32,
        a1: (2.0 * (k * k - 1.0) / a0) as f32,
        a2: ((1.0 - k / q + k * k) / a0) as f32,
    };
    let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let k = prewarp(f0);
    let a0 = 1.0 + k / q + k * k;
    let s2 = Coeffs { b0: 1.0, b1: -2.0, b2: 1.0, a1: (2.0 * (k * k - 1.0) / a0) as f32, a2: ((1.0 - k / q + k * k) / a0) as f32 };
    [s1, s2]
}

impl LoudnessMeter {
    pub fn new(sample_rate: f32, channels: usize) -> Self {
        let sr = sane_sr(sample_rate);
        let channels = channels.clamp(1, MAX_CHANNELS);
        let weights = if channels == 6 { vec![1.0, 1.0, 1.0, 0.0, 1.41, 1.41] } else { vec![1.0; channels] };
        let [c1, c2] = k_weighting(sr);
        let mut tp_coefs = [[0.0f32; TP_PHASES]; TP_TAPS];
        let total = TP_TAPS * TP_PHASES;
        let center = (total as f64 - 1.0) / 2.0;
        for i in 0..total {
            let t = (i as f64 - center) / TP_PHASES as f64;
            let sinc = if t.abs() < 1e-12 { 1.0 } else { libm::sin(PI * t) / (PI * t) };
            let x = i as f64 / (total as f64 - 1.0);
            let w = 0.42 - 0.5 * libm::cos(2.0 * PI * x) + 0.08 * libm::cos(4.0 * PI * x);
            if let Some(slot) = tp_coefs.get_mut(i / TP_PHASES).and_then(|tap| tap.get_mut(i % TP_PHASES)) {
                *slot = (sinc * w) as f32;
            }
        }
        for p in 0..TP_PHASES {
            let s: f32 = tp_coefs.iter().filter_map(|tap| tap.get(p)).sum();
            if s.abs() > 1e-6 {
                tp_coefs.iter_mut().filter_map(|tap| tap.get_mut(p)).for_each(|c| *c /= s);
            }
        }
        Self {
            sr,
            weights,
            filters: vec![[Biquad::new(c1), Biquad::new(c2)]; channels],
            block_len: (libm::roundf(sr * 0.1) as usize).max(1),
            block_pos: 0,
            block_acc: vec![0.0; channels],
            sub: [0.0; SUB_BLOCKS],
            sub_idx: 0,
            sub_filled: 0,
            hist_count: vec![0; HIST_BINS],
            hist_energy: vec![0.0; HIST_BINS],
            st_count: vec![0; HIST_BINS],
            st_energy: vec![0.0; HIST_BINS],
            tp_coefs,
            tp_hist: vec![[0.0; 2 * TP_TAPS]; channels],
            tp_pos: vec![0; channels],
            true_peak: 0.0,
            max_momentary: MIN_DB,
        }
    }

    pub fn set_channel_weight(&mut self, channel: usize, weight: f32) {
        if let Some(w) = self.weights.get_mut(channel) {
            *w = if weight.is_finite() { weight.clamp(0.0, 4.0) } else { 1.0 };
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    pub fn reset(&mut self) {
        for f in &mut self.filters {
            f[0].reset();
            f[1].reset();
        }
        self.block_pos = 0;
        self.block_acc.iter_mut().for_each(|v| *v = 0.0);
        self.sub = [0.0; SUB_BLOCKS];
        self.sub_idx = 0;
        self.sub_filled = 0;
        self.hist_count.iter_mut().for_each(|v| *v = 0);
        self.hist_energy.iter_mut().for_each(|v| *v = 0.0);
        self.st_count.iter_mut().for_each(|v| *v = 0);
        self.st_energy.iter_mut().for_each(|v| *v = 0.0);
        self.tp_hist.iter_mut().for_each(|h| *h = [0.0; 2 * TP_TAPS]);
        self.tp_pos.iter_mut().for_each(|p| *p = 0);
        self.true_peak = 0.0;
        self.max_momentary = MIN_DB;
    }

    pub fn process(&mut self, channels: &[&[f32]]) {
        let ch = self.filters.len().min(channels.len());
        let frames = channels.iter().take(ch).map(|c| c.len()).min().unwrap_or(0);
        for n in 0..frames {
            for c in 0..ch {
                let x = channels.get(c).and_then(|b| b.get(n)).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
                if let Some([f1, f2]) = self.filters.get_mut(c) {
                    let y = f2.process_sample(f1.process_sample(x));
                    if let Some(acc) = self.block_acc.get_mut(c) {
                        *acc += f64::from(y) * f64::from(y);
                    }
                }
                self.true_peak_sample(c, x);
            }
            self.block_pos += 1;
            if self.block_pos >= self.block_len {
                self.finish_sub_block();
            }
        }
    }

    fn true_peak_sample(&mut self, c: usize, x: f32) {
        let (Some(h), Some(pos)) = (self.tp_hist.get_mut(c), self.tp_pos.get_mut(c)) else { return };
        *pos = (*pos + TP_TAPS - 1) % TP_TAPS;
        let p = *pos;
        for slot in [p, p + TP_TAPS] {
            if let Some(v) = h.get_mut(slot) {
                *v = x;
            }
        }
        let Some(w) = h.get(p..p + TP_TAPS).and_then(|w| <&[f32; TP_TAPS]>::try_from(w).ok()) else { return };
        let mut y = [-0.0f32; TP_PHASES];
        for (cs, s) in self.tp_coefs.iter().zip(w) {
            for (acc, k) in y.iter_mut().zip(cs) {
                *acc += k * s;
            }
        }
        let mut peak = x.abs();
        for v in y {
            peak = peak.max(v.abs());
        }
        if peak > self.true_peak {
            self.true_peak = peak;
        }
    }

    fn finish_sub_block(&mut self) {
        let len = self.block_pos.max(1) as f64;
        let mut energy = 0.0;
        for (acc, w) in self.block_acc.iter_mut().zip(&self.weights) {
            energy += f64::from(*w) * *acc / len;
            *acc = 0.0;
        }
        self.block_pos = 0;
        if let Some(s) = self.sub.get_mut(self.sub_idx) {
            *s = energy;
        }
        self.sub_idx = (self.sub_idx + 1) % SUB_BLOCKS;
        self.sub_filled = (self.sub_filled + 1).min(SUB_BLOCKS);
        if self.sub_filled >= 4 {
            let z = self.recent_energy(4);
            let l = lufs(z);
            self.max_momentary = self.max_momentary.max(l);
            add_to_histogram(&mut self.hist_count, &mut self.hist_energy, l, z);
        }
        if self.sub_filled >= SUB_BLOCKS {
            let z = self.recent_energy(SUB_BLOCKS);
            add_to_histogram(&mut self.st_count, &mut self.st_energy, lufs(z), z);
        }
    }

    fn recent_energy(&self, n: usize) -> f64 {
        let n = n.min(self.sub_filled);
        if n == 0 {
            return 0.0;
        }
        let mut sum = 0.0;
        for k in 1..=n {
            let idx = (self.sub_idx + SUB_BLOCKS - k) % SUB_BLOCKS;
            sum += self.sub.get(idx).copied().unwrap_or(0.0);
        }
        sum / n as f64
    }

    pub fn momentary_lufs(&self) -> f32 {
        if self.sub_filled < 4 { MIN_DB } else { lufs(self.recent_energy(4)) }
    }

    pub fn short_term_lufs(&self) -> f32 {
        if self.sub_filled < 4 { MIN_DB } else { lufs(self.recent_energy(SUB_BLOCKS)) }
    }

    pub fn max_momentary_lufs(&self) -> f32 {
        self.max_momentary
    }

    pub fn integrated_lufs(&self) -> f32 {
        let (n, e) = gated_sums(&self.hist_count, &self.hist_energy, f32::NEG_INFINITY);
        if n == 0 {
            return MIN_DB;
        }
        let (n2, e2) = gated_sums(&self.hist_count, &self.hist_energy, lufs(e / n as f64) - 10.0);
        if n2 == 0 { MIN_DB } else { lufs(e2 / n2 as f64) }
    }

    pub fn loudness_range_lu(&self) -> f32 {
        let (n, e) = gated_sums(&self.st_count, &self.st_energy, f32::NEG_INFINITY);
        if n == 0 {
            return 0.0;
        }
        let gate = lufs(e / n as f64) - 20.0;
        let (total, _) = gated_sums(&self.st_count, &self.st_energy, gate);
        if total == 0 {
            return 0.0;
        }
        let percentile = |p: f64| {
            let rank = ((total - 1) as f64 * p) as u64;
            let mut seen = 0u64;
            for (i, c) in self.st_count.iter().enumerate() {
                if bin_center(i) > gate {
                    seen += c;
                    if seen > rank {
                        return bin_center(i);
                    }
                }
            }
            bin_center(HIST_BINS - 1)
        };
        (percentile(0.95) - percentile(0.10)).max(0.0)
    }

    pub fn true_peak_db(&self) -> f32 {
        gain_to_db(self.true_peak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db_to_gain;
    use core::f32::consts::TAU;

    fn noise(len: usize, seed: u64, amp: f32) -> Vec<f32> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                ((x >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    fn sine(freq: f32, amp: f32, sr: f32, len: usize) -> Vec<f32> {
        (0..len).map(|i| amp * (TAU * freq * i as f32 / sr).sin()).collect()
    }

    fn true_peak_reference(coefs: &[[f32; TP_PHASES]; TP_TAPS], x: &[f32]) -> f32 {
        let mut h = [0.0f32; TP_TAPS];
        let mut tp = 0.0f32;
        for v in x.iter().map(|v| if v.is_finite() { *v } else { 0.0 }) {
            h.copy_within(0..TP_TAPS - 1, 1);
            h[0] = v;
            let mut peak = v.abs();
            for p in 0..TP_PHASES {
                let y: f32 = coefs.iter().zip(h.iter()).map(|(c, b)| c[p] * b).sum();
                peak = peak.max(y.abs());
            }
            if peak > tp {
                tp = peak;
            }
        }
        tp
    }

    #[test]
    fn true_peak_matches_the_shifted_history() {
        let sr = 48_000.0;
        let len = 20_000;
        let mut l: Vec<f32> = (0..len).map(|i| 0.6 * (TAU * 0.25 * i as f32 + 0.7).sin()).zip(noise(len, 1, 0.3)).map(|(a, b)| a + b).collect();
        let r = noise(len, 2, 0.9);
        l[123] = f32::NAN;
        l[4_567] = f32::INFINITY;
        for block in [1, 7, 480, len] {
            let mut m = LoudnessMeter::new(sr, 2);
            let want = true_peak_reference(&m.tp_coefs, &l).max(true_peak_reference(&m.tp_coefs, &r));
            for at in (0..len).step_by(block) {
                let n = block.min(len - at);
                m.process(&[&l[at..at + n], &r[at..at + n]]);
            }
            assert_eq!(m.true_peak.to_bits(), want.to_bits(), "block {block}");
            m.reset();
            let quiet = noise(500, 3, 0.1);
            m.process(&[&quiet, &quiet]);
            assert_eq!(m.true_peak.to_bits(), true_peak_reference(&m.tp_coefs, &quiet).to_bits(), "after reset, block {block}");
        }
    }

    #[test]
    fn loudness_997hz_minus20_stereo_reads_minus20() {
        let sr = 48_000.0;
        let x = sine(997.0, db_to_gain(-20.0), sr, 48_000 * 10);
        let mut m = LoudnessMeter::new(sr, 2);
        m.process(&[&x, &x]);
        assert!((m.integrated_lufs() + 20.0).abs() < 0.1, "integrated {}", m.integrated_lufs());
        assert!((m.momentary_lufs() + 20.0).abs() < 0.1, "momentary {}", m.momentary_lufs());
        assert!((m.short_term_lufs() + 20.0).abs() < 0.1, "short {}", m.short_term_lufs());
        assert!((m.true_peak_db() + 20.0).abs() < 0.2, "tp {}", m.true_peak_db());
    }

    #[test]
    fn loudness_stays_bounded_at_low_sample_rates() {
        for sr in [1000.0f32, 1200.0, 1600.0, 2000.0, 3000.0, 3400.0, 8000.0, 48_000.0] {
            let len = sr as usize;
            let mut m = LoudnessMeter::new(sr, 1);
            assert_eq!(m.sample_rate(), sr);
            m.process(&[&sine(100.0, 0.5, sr, len)]);
            for level in [m.integrated_lufs(), m.momentary_lufs(), m.short_term_lufs()] {
                assert!(level.is_finite() && (-30.0..=0.0).contains(&level), "{sr}: {level}");
            }
        }
    }

    #[test]
    fn loudness_gating_ignores_silence() {
        let sr = 48_000.0;
        let mut x = sine(997.0, db_to_gain(-20.0), sr, 48_000 * 5);
        x.extend(std::iter::repeat_n(0.0, 48_000 * 20));
        let mut m = LoudnessMeter::new(sr, 2);
        m.process(&[&x, &x]);
        assert!((m.integrated_lufs() + 20.0).abs() < 0.2, "{}", m.integrated_lufs());
        assert!(m.momentary_lufs() < -100.0);
        m.reset();
        assert_eq!(m.integrated_lufs(), -144.0);
        assert_eq!(m.loudness_range_lu(), 0.0);
    }

    #[test]
    fn true_peak_catches_intersample_overs() {
        let x: Vec<f32> = (0..48_000).map(|i| (TAU * 0.25 * (i % 4) as f32 + TAU / 8.0).sin()).collect();
        assert!(x.iter().fold(0.0f32, |m, v| m.max(v.abs())) < 0.71);
        let mut m = LoudnessMeter::new(48_000.0, 1);
        m.process(&[&x]);
        assert!(m.true_peak_db() > -0.5, "{}", m.true_peak_db());
    }

    #[test]
    fn peak_meter_ballistics() {
        let mut m = PeakMeter::new(48_000.0);
        m.process(&[0.5; 480]);
        assert!((m.level_db() + 6.02).abs() < 0.01);
        m.process(&vec![0.0; 48_000]);
        assert!((m.level_db() - (-6.02 - 20.0)).abs() < 0.1, "{}", m.level_db());
        assert!((m.peak_hold_db() + 6.02).abs() < 0.01);
        assert!(!m.clipped());
        m.process(&[1.0]);
        assert!(m.clipped());
        m.reset_clip();
        assert!(!m.clipped());
        let mut r = RmsMeter::new(48_000.0);
        r.process(&sine(1000.0, 1.0, 48_000.0, 48_000));
        assert!((r.rms_db() + 3.01).abs() < 0.2, "{}", r.rms_db());
    }

    fn measure(segments: &[(f32, f64)]) -> LoudnessMeter {
        let sr = 48_000.0;
        let mut m = LoudnessMeter::new(sr as f32, 2);
        let mut buf = vec![0.0f32; 4800];
        let mut phase = 0u64;
        for &(db, secs) in segments {
            let amp = f64::from(db_to_gain(db));
            let mut left = (secs * sr).round() as usize;
            while left > 0 {
                let n = left.min(buf.len());
                for s in &mut buf[..n] {
                    *s = (amp * (core::f64::consts::TAU * 1000.0 * (phase % 48) as f64 / sr).sin()) as f32;
                    phase += 1;
                }
                m.process(&[&buf[..n], &buf[..n]]);
                left -= n;
            }
        }
        m
    }

    #[test]
    fn ebu_tech_3341_cases() {
        for level in [-23.0f32, -33.0] {
            let m = measure(&[(level, 20.0)]);
            for got in [m.momentary_lufs(), m.short_term_lufs(), m.integrated_lufs()] {
                assert!((got - level).abs() < 0.1, "{level}: {got}");
            }
        }
        let cases: [&[(f32, f64)]; 3] = [
            &[(-36.0, 10.0), (-23.0, 20.0), (-36.0, 10.0)],
            &[(-72.0, 10.0), (-36.0, 10.0), (-23.0, 20.0), (-36.0, 10.0), (-72.0, 10.0)],
            &[(-26.0, 20.0), (-20.0, 20.1), (-26.0, 20.0)],
        ];
        for case in cases {
            let i = measure(case).integrated_lufs();
            assert!((i + 23.0).abs() < 0.1, "{case:?}: {i}");
        }
    }

    #[test]
    fn ebu_tech_3342_cases() {
        let cases: [(&[(f32, f64)], f32); 4] = [
            (&[(-20.0, 20.0), (-30.0, 20.0)], 10.0),
            (&[(-20.0, 20.0), (-15.0, 20.0)], 5.0),
            (&[(-40.0, 20.0), (-20.0, 20.0)], 20.0),
            (&[(-50.0, 20.0), (-35.0, 20.0), (-20.0, 20.0), (-35.0, 20.0), (-50.0, 20.0)], 15.0),
        ];
        for (case, want) in cases {
            let lra = measure(case).loudness_range_lu();
            assert!((lra - want).abs() < 1.0, "{case:?}: {lra}");
        }
    }
}
