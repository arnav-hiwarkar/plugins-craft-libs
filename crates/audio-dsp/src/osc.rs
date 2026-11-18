use core::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Waveform {
    Sine,
    Square,
    Saw,
    Triangle,
    WhiteNoise,
    PinkNoise,
}

impl Waveform {
    pub const ALL: [Waveform; 6] = [Waveform::Sine, Waveform::Square, Waveform::Saw, Waveform::Triangle, Waveform::WhiteNoise, Waveform::PinkNoise];

    pub fn from_index(i: usize) -> Waveform {
        Self::ALL.get(i).copied().unwrap_or(Waveform::Sine)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Rng {
        Rng(if seed == 0 { 0x9E37_79B9 } else { seed })
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    #[inline]
    pub fn bipolar(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PinkNoise {
    b: [f32; 7],
}

impl PinkNoise {
    pub fn new() -> PinkNoise {
        PinkNoise { b: [0.0; 7] }
    }

    #[inline]
    pub fn next(&mut self, white: f32) -> f32 {
        let [b0, b1, b2, b3, b4, b5, b6] = &mut self.b;
        *b0 = 0.99886 * *b0 + white * 0.0555179;
        *b1 = 0.99332 * *b1 + white * 0.0750759;
        *b2 = 0.96900 * *b2 + white * 0.153_852;
        *b3 = 0.86650 * *b3 + white * 0.3104856;
        *b4 = 0.55000 * *b4 + white * 0.5329522;
        *b5 = -0.7616 * *b5 - white * 0.016_898;
        let out = *b0 + *b1 + *b2 + *b3 + *b4 + *b5 + *b6 + white * 0.5362;
        *b6 = white * 0.115926;
        out * 0.11
    }
}

#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        0.0
    } else if t < dt {
        let t = t / dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Osc {
    phase: f32,
    rng: Rng,
    pink: PinkNoise,
}

impl Osc {
    pub fn new(seed: u32) -> Osc {
        Osc { phase: 0.0, rng: Rng::new(seed), pink: PinkNoise::new() }
    }

    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.pink = PinkNoise::new();
    }

    pub fn phase(&self) -> f32 {
        self.phase
    }

    pub fn set_phase(&mut self, phase: f32) {
        let p = if phase.is_finite() { phase - libm::floorf(phase) } else { 0.0 };
        self.phase = if p < 1.0 { p } else { 0.0 };
    }

    #[inline]
    pub fn next(&mut self, wave: Waveform, inc: f32) -> f32 {
        let dt = if inc.is_finite() { inc.clamp(0.0, 0.49) } else { 0.0 };
        let t = self.phase;
        let out = match wave {
            Waveform::Sine => libm::sinf(t * TAU),
            Waveform::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
            Waveform::Square => {
                let naive = if t < 0.5 { 1.0 } else { -1.0 };
                let t2 = if t + 0.5 >= 1.0 { t - 0.5 } else { t + 0.5 };
                naive + poly_blep(t, dt) - poly_blep(t2, dt)
            }
            Waveform::Triangle => {
                let u = t + 0.25;
                let u = if u >= 1.0 { u - 1.0 } else { u };
                1.0 - 4.0 * (u - 0.5).abs()
            }
            Waveform::WhiteNoise => self.rng.bipolar(),
            Waveform::PinkNoise => {
                let w = self.rng.bipolar();
                self.pink.next(w).clamp(-1.0, 1.0)
            }
        };
        self.phase += dt;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        out
    }
}

#[inline]
pub fn note_hz(note: f32) -> f32 {
    440.0 * libm::powf(2.0, (note - 69.0) / 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_quarter_steps() {
        let mut o = Osc::new(1);
        for want in [0.0, 1.0, 0.0, -1.0] {
            let got = o.next(Waveform::Sine, 0.25);
            assert!((got - want).abs() < 1e-6, "{got} != {want}");
        }
        o.set_phase(1.25);
        assert_eq!(o.phase(), 0.25);
    }

    #[test]
    fn every_waveform_is_bounded() {
        for wave in Waveform::ALL {
            let mut o = Osc::new(3);
            for _ in 0..48_000 {
                let x = o.next(wave, 440.0 / 48_000.0);
                assert!(x.is_finite() && x.abs() <= 1.05, "{wave:?} {x}");
            }
        }
        assert_eq!(Waveform::from_index(99), Waveform::Sine);
    }

    #[test]
    fn white_noise_is_seeded_and_centred() {
        let run = || {
            let mut o = Osc::new(7);
            (0..48_000).map(|_| o.next(Waveform::WhiteNoise, 0.0).to_bits()).collect::<Vec<u32>>()
        };
        let a = run();
        assert_eq!(a, run());
        let mean = a.iter().map(|b| f64::from(f32::from_bits(*b))).sum::<f64>() / a.len() as f64;
        assert!(mean.abs() < 0.02, "{mean}");
        assert_eq!(note_hz(69.0), 440.0);
    }
}
