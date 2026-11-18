use crate::util::time_coef;

#[derive(Debug, Clone, Copy)]
pub struct Smoother {
    cur: f32,
    target: f32,
    coef: f32,
}

impl Smoother {
    pub fn new(v: f32) -> Smoother {
        let v = if v.is_finite() { v } else { 0.0 };
        Smoother { cur: v, target: v, coef: 0.0 }
    }

    pub fn set_time(&mut self, ms: f32, sr: f32) {
        self.coef = time_coef(ms, sr);
    }

    pub fn set(&mut self, v: f32) {
        if v.is_finite() {
            self.target = v;
        }
    }

    pub fn snap(&mut self) {
        self.cur = self.target;
    }

    pub fn value(&self) -> f32 {
        self.cur
    }

    pub fn settling(&self) -> bool {
        self.cur != self.target
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f32 {
        self.step(self.coef)
    }

    pub fn advance(&mut self, n: usize) -> f32 {
        self.step(libm::powf(self.coef, n as f32))
    }

    #[inline]
    fn step(&mut self, k: f32) -> f32 {
        if self.cur != self.target {
            self.cur = self.target + (self.cur - self.target) * k;
            if (self.cur - self.target).abs() <= 1.0e-6 * (1.0 + self.target.abs()) {
                self.cur = self.target;
            }
        }
        self.cur
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rising() -> Smoother {
        let mut s = Smoother::new(0.0);
        s.set_time(10.0, 48_000.0);
        s.set(1.0);
        s
    }

    #[test]
    fn one_pole_time_constant() {
        let mut s = rising();
        let mut v = 0.0;
        for _ in 0..480 {
            v = s.next();
        }
        assert!((0.632..0.633).contains(&v), "{v}");
        assert!(s.settling());
        let mut b = rising();
        assert!((b.advance(480) - v).abs() < 1e-5);
        b.set(f32::NAN);
        b.snap();
        assert_eq!(b.value(), 1.0);
        assert!(!b.settling());
    }
}
