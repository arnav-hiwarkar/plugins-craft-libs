use crate::util::{flush, ms_to_samples, time_coef};

const SILENT: f32 = 1.0e-5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AdsrRates {
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
}

impl AdsrRates {
    pub fn new(a_ms: f32, d_ms: f32, sustain: f32, r_ms: f32, sr: f32) -> AdsrRates {
        let exp60 = |ms: f32| libm::expf(libm::logf(0.001) / ms_to_samples(ms, sr).max(1.0));
        let sustain = if sustain.is_finite() { sustain.clamp(0.0, 1.0) } else { 0.0 };
        AdsrRates { attack: 1.0 / ms_to_samples(a_ms, sr).max(1.0), decay: exp60(d_ms), sustain, release: exp60(r_ms) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adsr {
    stage: Stage,
    level: f32,
}

impl Default for Adsr {
    fn default() -> Self {
        Self::new()
    }
}

impl Adsr {
    pub const fn new() -> Adsr {
        Adsr { stage: Stage::Idle, level: 0.0 }
    }

    pub fn gate_on(&mut self) {
        self.stage = Stage::Attack;
    }

    pub fn gate_off(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    #[inline]
    pub fn next(&mut self, r: &AdsrRates) -> f32 {
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                self.level += r.attack;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level = r.sustain + (self.level - r.sustain) * r.decay;
                if (self.level - r.sustain).abs() < 1e-4 {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = r.sustain,
            Stage::Release => {
                self.level *= r.release;
                if self.level < SILENT {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Follower {
    attack: f32,
    release: f32,
    env: f32,
}

impl Follower {
    pub fn new(attack_ms: f32, release_ms: f32, sr: f32) -> Follower {
        let mut f = Follower { attack: 0.0, release: 0.0, env: 0.0 };
        f.set_times(attack_ms, release_ms, sr);
        f
    }

    pub fn set_times(&mut self, attack_ms: f32, release_ms: f32, sr: f32) {
        self.attack = time_coef(attack_ms, sr);
        self.release = time_coef(release_ms, sr);
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = if x.is_finite() { x.abs() } else { 0.0 };
        let k = if x > self.env { self.attack } else { self.release };
        self.env = flush(x + (self.env - x) * k);
        self.env
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adsr_stages() {
        let r = AdsrRates::new(10.0, 100.0, 0.5, 100.0, 48_000.0);
        let mut e = Adsr::new();
        e.gate_on();
        for _ in 0..481 {
            e.next(&r);
        }
        assert_eq!(e.stage(), Stage::Decay);
        assert!(e.level() > 0.99, "{}", e.level());
        for _ in 0..48_000 {
            e.next(&r);
        }
        assert_eq!(e.stage(), Stage::Sustain);
        assert_eq!(e.level(), 0.5);
        e.gate_off();
        for _ in 0..4_800 {
            e.next(&r);
        }
        assert!((e.level() - 0.0005).abs() < 2e-5, "{}", e.level());
        for _ in 0..48_000 {
            e.next(&r);
        }
        assert_eq!(e.stage(), Stage::Idle);
        assert_eq!(e.level(), 0.0);
    }

    #[test]
    fn follower_attack_and_release() {
        let mut f = Follower::new(10.0, 100.0, 48_000.0);
        let mut v = 0.0;
        for _ in 0..480 {
            v = f.process(1.0);
        }
        assert!((0.632..0.633).contains(&v), "{v}");
        for _ in 0..4_800 {
            v = f.process(0.0);
        }
        assert!((v - 0.632 * 0.3679).abs() < 0.002, "{v}");
        let after_nan = f.process(f32::NAN);
        assert!(after_nan.is_finite() && after_nan < v);
    }
}
