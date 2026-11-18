#![cfg_attr(not(test), no_std)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

extern crate alloc;

pub mod biquad;
pub mod delay;
pub mod envelope;
pub mod fft;
pub mod meter;
pub mod osc;
pub mod oversample;
pub mod pan;
pub mod smooth;
pub mod svf;

mod util;

#[cfg(test)]
mod tests;

pub const MIN_DB: f32 = -144.0;

pub fn db_to_gain(db: f32) -> f32 {
    if db.is_nan() || db <= MIN_DB { 0.0 } else { libm::powf(10.0, db.min(200.0) / 20.0) }
}

pub fn gain_to_db(g: f32) -> f32 {
    let a = g.abs();
    if a.is_nan() {
        return MIN_DB;
    }
    if a.is_infinite() {
        return f32::MAX;
    }
    (20.0 * libm::log10f(a)).max(MIN_DB)
}
