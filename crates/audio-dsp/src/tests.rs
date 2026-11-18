use crate::biquad::{Biquad, DcBlocker, FilterType};
use crate::delay::DelayLine;
use crate::envelope::{Adsr, AdsrRates, Follower};
use crate::fft::{Complex, Fft, Spectrum};
use crate::meter::{LoudnessMeter, PeakMeter, RmsMeter};
use crate::osc::{Osc, Waveform};
use crate::oversample::{Factor, Oversampler};
use crate::pan::{self, MAX_SPEAKERS, PanLaw, SpeakerPos, SurroundParams};
use crate::smooth::Smoother;
use crate::svf::{Svf, SvfCoeffs, SvfMode};

fn signal(len: usize) -> Vec<f32> {
    (0..len).map(|i| 0.5 * (i as f32 * 0.031).sin() + 0.25 * (i as f32 * 0.43).sin()).collect()
}

#[test]
fn process_allocates_nothing() {
    let sr = 48_000.0;
    let mut biquad = Biquad::design(FilterType::Peak, 1000.0, 1.0, 6.0, sr);
    let mut svf = Svf::new(SvfCoeffs::design(SvfMode::LowPass, 1000.0, 0.7, 0.0, sr));
    let mut smoother = Smoother::new(0.0);
    smoother.set_time(20.0, sr);
    smoother.set(1.0);
    let mut dc = DcBlocker::new(5.0, sr);
    let mut delay = DelayLine::new(4800);
    let mut over = Oversampler::new(Factor::X8, 128);
    let rates = AdsrRates::new(5.0, 50.0, 0.6, 80.0, sr);
    let mut adsr = Adsr::new();
    adsr.gate_on();
    let mut follower = Follower::new(1.0, 50.0, sr);
    let mut peak = PeakMeter::new(sr);
    let mut rms = RmsMeter::new(sr);
    let mut loud = LoudnessMeter::new(sr, 2);
    let mut osc = Osc::new(1);
    let layout =
        [SpeakerPos { az: -30.0, el: 0.0, lfe: false }, SpeakerPos { az: 30.0, el: 0.0, lfe: false }, SpeakerPos { az: 0.0, el: 0.0, lfe: false }];
    let params = SurroundParams { x: 0.3, y: 0.5, z: 0.0, divergence: 0.2, center: 0.5 };
    let mut gains = [0.0f32; MAX_SPEAKERS];
    let fft = Fft::new(9);
    let mut bins = vec![Complex::default(); 512];
    let mut spectrum = Spectrum::new(9);
    let source = signal(512);
    let mut block = [0.0f32; 128];
    let mut right = [0.0f32; 128];
    let mut sink = 0.0f32;

    let info = allocation_counter::measure(|| {
        for chunk in source.chunks(128) {
            block.copy_from_slice(chunk);
            biquad.process_block(&mut block);
            for (i, s) in block.iter_mut().enumerate() {
                svf.set(SvfMode::LowPass, 500.0 + 10.0 * i as f32, 0.7, 0.0, sr);
                *s = svf.process_sample(*s) * smoother.next();
                *s = dc.process(*s);
                delay.push(*s);
                *s += delay.read(10.5) + delay.read_cubic(20.25) + delay.tap(3);
                *s *= adsr.next(&rates);
                sink += follower.process(*s);
            }
            sink += smoother.advance(128);
            over.process(&mut block, |high| high.iter_mut().for_each(|v| *v *= 0.5));
            peak.process(&block);
            rms.process(&block);
            for (r, s) in right.iter_mut().zip(&block) {
                *r = -s;
            }
            loud.process(&[&block, &right]);
            sink += peak.level_db() + peak.peak_hold_db() + rms.rms_db();
            sink += loud.momentary_lufs() + loud.short_term_lufs() + loud.integrated_lufs() + loud.max_momentary_lufs();
            sink += loud.loudness_range_lu() + loud.true_peak_db();
            for wave in Waveform::ALL {
                sink += osc.next(wave, 440.0 / sr);
            }
            let (l, r) = pan::gains(0.3, PanLaw::Minus3);
            sink += l + r;
            pan::surround_gains(&layout, &params, &mut gains);
            pan::ambisonic_encode(30.0, 10.0, 0.1, &mut gains);
            for (c, x) in bins.iter_mut().zip(&source) {
                *c = Complex { re: *x, im: 0.0 };
            }
            fft.forward(&mut bins);
            fft.inverse(&mut bins);
            sink += spectrum.analyze(&source).iter().sum::<f32>();
        }
    });
    assert_eq!(info.count_total, 0);
    assert!(sink.is_finite());
}

fn cut<F: FnMut(&mut [f32])>(len: usize, block: usize, mut run: F) -> Vec<u32> {
    let mut x = signal(len);
    for chunk in x.chunks_mut(block) {
        run(chunk);
    }
    x.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn block_cuts_do_not_change_output() {
    let sr = 48_000.0;
    let mut outputs = Vec::new();
    for block in [1, 7, 128, 4096] {
        let mut b = Biquad::design(FilterType::LowShelf, 300.0, 0.7, 4.0, sr);
        let mut s = Svf::new(SvfCoeffs::design(SvfMode::BandPass, 2000.0, 2.0, 0.0, sr));
        let mut o = Oversampler::new(Factor::X4, 128);
        outputs.push((
            cut(4096, block, |c| b.process_block(c)),
            cut(4096, block, |c| s.process_block(c)),
            cut(4096, block, |c| o.process(c, |h| h.iter_mut().for_each(|v| *v = v.tanh()))),
        ));
    }
    for other in &outputs[1..] {
        assert!(outputs[0] == *other);
    }
}
