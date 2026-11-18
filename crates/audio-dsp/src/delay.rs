use alloc::vec;
use alloc::vec::Vec;

#[derive(Debug, Clone)]
pub struct DelayLine {
    buf: Vec<f32>,
    mask: usize,
    pos: usize,
}

impl DelayLine {
    pub fn new(max_delay: usize) -> DelayLine {
        let len = max_delay.saturating_add(4).clamp(4, 1 << 26).next_power_of_two();
        DelayLine { buf: vec![0.0; len], mask: len - 1, pos: 0 }
    }

    pub fn clear(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
    }

    pub fn max_delay(&self) -> f32 {
        self.buf.len().saturating_sub(3) as f32
    }

    #[inline]
    pub fn push(&mut self, x: f32) {
        if let Some(s) = self.buf.get_mut(self.pos) {
            *s = x;
        }
        self.pos = (self.pos + 1) & self.mask;
    }

    #[inline]
    pub fn tap(&self, d: usize) -> f32 {
        let idx = self.pos.wrapping_sub(d) & self.mask;
        self.buf.get(idx).copied().unwrap_or(0.0)
    }

    #[inline]
    pub fn read(&self, d: f32) -> f32 {
        let d = if d.is_finite() { d.clamp(1.0, self.max_delay().max(1.0)) } else { 1.0 };
        let i = d as usize;
        let f = d - i as f32;
        let a = self.tap(i);
        let b = self.tap(i + 1);
        a + (b - a) * f
    }

    #[inline]
    pub fn read_cubic(&self, d: f32) -> f32 {
        let d = if d.is_finite() { d.clamp(2.0, (self.max_delay() - 1.0).max(2.0)) } else { 2.0 };
        let i = d as usize;
        let f = d - i as f32;
        let xm1 = self.tap(i - 1);
        let x0 = self.tap(i);
        let x1 = self.tap(i + 1);
        let x2 = self.tap(i + 2);
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * f + c2) * f + c1) * f + x0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_and_fractional_taps() {
        let mut d = DelayLine::new(16);
        for i in 0..10 {
            d.push(i as f32);
        }
        assert_eq!(d.tap(1), 9.0);
        assert_eq!(d.read(2.5), 7.5);
        assert_eq!(d.read_cubic(3.0), 7.0);
        assert_eq!(d.read(f32::NAN), 9.0);
        d.clear();
        assert_eq!(d.tap(1), 0.0);
        assert_eq!(DelayLine::new(usize::MAX).max_delay(), (1u32 << 26) as f32 - 3.0);
    }
}
