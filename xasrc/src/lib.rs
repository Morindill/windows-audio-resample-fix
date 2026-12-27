//! Sinc resampler that replaces the linear interpolation inside XAudio2.
//! A patched XAudio2_9.dll imports `xasrc_resample` and calls it for every block.

use std::cell::RefCell;
use std::sync::LazyLock;

/// Filter length in input frames; the output is delayed by half of it.
const TAPS: usize = 60;
/// Input frames kept between blocks, per channel. The patch sizes XAudio2's buffer to match.
pub const HISTORY: usize = 64;
const PHASES: usize = 256;
const BANKS: usize = 17;
/// Cutoff as a fraction of the input Nyquist frequency when not downsampling.
const CUTOFF: f64 = 0.966;
/// Kaiser window shape for 100 dB of stopband attenuation.
const BETA: f64 = 0.1102 * (100.0 - 8.7);

/// Layout of XAudio2's `SSRCParameters` (x64). Counts and position are in samples.
#[repr(C, packed(4))]
pub struct Params {
    input: *const u8,
    output: *mut f32,
    history: *mut f32,
    phase: f32,
    step: f32,
    format: u32,
    input_samples: usize,
    output_samples: usize,
    channels: usize,
    position: isize,
}

type Phase = [f32; TAPS];

fn bessel_i0(x: f64) -> f64 {
    let (mut term, mut sum, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

/// One filter per cutoff; bank `b` serves steps up to 2^(b/8).
static TABLES: LazyLock<Vec<Vec<Phase>>> = LazyLock::new(|| {
    let half = TAPS as f64 / 2.0;
    let norm = bessel_i0(BETA);
    (0..BANKS)
        .map(|bank| {
            let cutoff = CUTOFF / 2f64.powf(bank as f64 / 8.0);
            (0..=PHASES)
                .map(|phase| {
                    let fraction = phase as f64 / PHASES as f64;
                    let mut taps = [0f64; TAPS];
                    for (k, tap) in taps.iter_mut().enumerate() {
                        let x = k as f64 - (half - 1.0) - fraction;
                        let window = bessel_i0(BETA * (1.0 - (x / half) * (x / half)).max(0.0).sqrt()) / norm;
                        let angle = std::f64::consts::PI * cutoff * x;
                        let sinc = if angle.abs() < 1e-9 { 1.0 } else { angle.sin() / angle };
                        *tap = cutoff * sinc * window;
                    }
                    let sum: f64 = taps.iter().sum();
                    taps.map(|tap| (tap / sum) as f32)
                })
                .collect()
        })
        .collect()
});

fn bank_for(step: f32) -> usize {
    if step <= 1.0001 {
        0
    } else {
        ((step.log2() * 8.0).ceil() as usize).min(BANKS - 1)
    }
}

fn dot(taps: &Phase, samples: &[f32]) -> f32 {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    let samples: &Phase = samples[..TAPS].try_into().unwrap();
    // SAFETY: SSE is baseline on both targets and both arrays hold TAPS floats.
    unsafe {
        let mut sum = _mm_setzero_ps();
        for i in (0..TAPS).step_by(4) {
            let product = _mm_mul_ps(_mm_loadu_ps(taps.as_ptr().add(i)), _mm_loadu_ps(samples.as_ptr().add(i)));
            sum = _mm_add_ps(sum, product);
        }
        sum = _mm_add_ps(sum, _mm_movehl_ps(sum, sum));
        sum = _mm_add_ss(sum, _mm_shuffle_ps(sum, sum, 1));
        _mm_cvtss_f32(sum)
    }
}

/// Converts the integer or float input of `format` to float.
unsafe fn read_sample(input: *const u8, index: usize, format: u32) -> f32 {
    match format {
        0 => (f32::from(*input.add(index)) - 128.0) / 128.0,
        1 => f32::from(input.cast::<i16>().add(index).read_unaligned()) / 32768.0,
        2 | 4 => {
            let p = input.add(index * 3);
            i32::from_le_bytes([0, *p, *p.add(1), *p.add(2)]) as f32 / 2147483648.0
        }
        3 | 5 | 6 => input.cast::<i32>().add(index).read_unaligned() as f32 / 2147483648.0,
        _ => input.cast::<f32>().add(index).read_unaligned(),
    }
}

thread_local! {
    static WORK: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

/// Produces one block. Phase and position advance exactly as in XAudio2's linear
/// kernels, so its input frame accounting stays valid.
///
/// # Safety
/// `params` must describe valid buffers, with room for `HISTORY` frames of history.
#[no_mangle]
pub unsafe extern "system" fn xasrc_resample(params: *mut Params) {
    let p = params.read_unaligned();
    let channels = p.channels;
    if channels == 0 {
        return;
    }
    let frames = p.input_samples / channels;
    let out_frames = p.output_samples / channels;
    let stride = HISTORY + frames;
    let start = (p.position / channels as isize).max(TAPS as isize - HISTORY as isize);
    let step = p.step;
    let whole = step as isize;
    let fraction_step = step - whole as f32;

    WORK.with_borrow_mut(|work| {
        work.clear();
        work.resize(stride * channels, 0.0);
        for (c, lane) in work.chunks_exact_mut(stride).enumerate() {
            for (i, sample) in lane[..HISTORY].iter_mut().enumerate() {
                *sample = *p.history.add(i * channels + c);
            }
            for (i, sample) in lane[HISTORY..].iter_mut().enumerate() {
                *sample = read_sample(p.input, i * channels + c, p.format);
            }
        }

        let bank = &TABLES[bank_for(step)];
        let (mut position, mut phase) = (start, p.phase);
        for i in 0..out_frames {
            let newest = (HISTORY as isize + position.min(frames as isize - 1)) as usize;
            let first = newest + 1 - TAPS;
            let output = p.output.add(i * channels);
            if step == 1.0 && phase == 0.0 {
                // Same rate: a plain delay of the same length as the filter.
                for c in 0..channels {
                    *output.add(c) = work[c * stride + first + TAPS / 2 - 1];
                }
            } else {
                let scaled = phase.clamp(0.0, 1.0) * PHASES as f32;
                let row = (scaled as usize).min(PHASES - 1);
                let blend = scaled - row as f32;
                let taps: Phase = std::array::from_fn(|k| bank[row][k] + (bank[row + 1][k] - bank[row][k]) * blend);
                for c in 0..channels {
                    *output.add(c) = dot(&taps, &work[c * stride + first..]);
                }
            }
            phase += fraction_step;
            position += whole;
            if phase >= 1.0 {
                phase -= 1.0;
                position += 1;
            }
        }

        for c in 0..channels {
            for i in 0..HISTORY {
                *p.history.add(i * channels + c) = work[c * stride + frames + i];
            }
        }
        std::ptr::addr_of_mut!((*params).phase).write_unaligned(phase);
        let consumed = (frames as isize - 1).max(position) - frames as isize;
        std::ptr::addr_of_mut!((*params).position).write_unaligned(consumed * channels as isize);
    });
}

/// Builds the tables when the DLL loads, not on the first audio block.
#[cfg(windows)]
#[no_mangle]
pub extern "system" fn DllMain(_module: usize, reason: u32, _reserved: usize) -> i32 {
    if reason == 1 {
        LazyLock::force(&TABLES);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Streams a tone through the kernel in blocks, choosing each block's input
    /// length the way CAudioSRC::CalcInputFrames does.
    fn stream(input: &[f32], steps: impl Fn(usize) -> f32, blocks: usize, channels: usize) -> Vec<f32> {
        let mut history = vec![0f32; HISTORY * channels];
        let (mut phase, mut position, mut used) = (0f32, 0isize, 0usize);
        let mut output = Vec::new();
        for block in 0..blocks {
            let step = steps(block);
            let out_frames = 480;
            let frames = if step == 1.0 {
                (phase, position) = (0.0, 0);
                out_frames
            } else {
                let exact = f64::from(out_frames as f32 * step) + f64::from(phase);
                (position / channels as isize + 1 + exact as isize) as usize
            };
            let feed: Vec<f32> = input[used..used + frames].iter().flat_map(|&s| vec![s; channels]).collect();
            used += frames;
            let mut out = vec![0f32; out_frames * channels];
            let mut params = Params {
                input: feed.as_ptr().cast(),
                output: out.as_mut_ptr(),
                history: history.as_mut_ptr(),
                phase,
                step,
                format: 7,
                input_samples: frames * channels,
                output_samples: out_frames * channels,
                channels,
                position,
            };
            unsafe { xasrc_resample(&mut params) };
            (phase, position) = (params.phase, params.position);
            output.extend(out);
        }
        output
    }

    fn tone(hz: f64, rate: f64) -> Vec<f32> {
        (0..200_000).map(|i| (0.5 * (2.0 * PI * hz * i as f64 / rate).sin()) as f32).collect()
    }

    /// Level of one frequency relative to the 0.5 input amplitude, in dB.
    fn level(signal: &[f32], hz: f64, rate: f64) -> f64 {
        let n = signal.len() as f64;
        let (mut re, mut im, mut weight) = (0.0, 0.0, 0.0);
        for (i, &s) in signal.iter().enumerate() {
            let w = 0.42 - 0.5 * (2.0 * PI * i as f64 / n).cos() + 0.08 * (4.0 * PI * i as f64 / n).cos();
            let angle = 2.0 * PI * hz * i as f64 / rate;
            re += w * f64::from(s) * angle.cos();
            im += w * f64::from(s) * angle.sin();
            weight += w;
        }
        20.0 * (2.0 * re.hypot(im) / weight / 0.5).max(1e-12).log10()
    }

    #[test]
    fn upsampling_keeps_the_tone_and_removes_the_image() {
        for hz in [1000.0, 10000.0, 18900.0] {
            let out = stream(&tone(hz, 44100.0), |_| 44100.0 / 48000.0, 60, 1);
            let steady = &out[4800..];
            assert!(level(steady, hz, 48000.0).abs() < 0.2, "{hz} {}", level(steady, hz, 48000.0));
            let image = (44100.0 - hz).min(48000.0 - (44100.0 - hz));
            assert!(level(steady, image, 48000.0) < -80.0, "{hz} {}", level(steady, image, 48000.0));
        }
    }

    #[test]
    fn same_rate_is_a_bit_exact_delay() {
        let input = tone(1234.0, 48000.0);
        let out = stream(&input, |_| 1.0, 10, 2);
        for i in TAPS..4800 {
            assert_eq!(out[i * 2], input[i - TAPS / 2]);
            assert_eq!(out[i * 2 + 1], out[i * 2]);
        }
        // The filtering path must have the same delay as the copying path.
        let filtered = stream(&input, |_| 0.5, 10, 1);
        for i in TAPS..2400 {
            assert!((filtered[i * 2] - input[i - TAPS / 2]).abs() < 1e-3, "frame {i}");
        }
    }

    #[test]
    fn changing_pitch_stays_continuous() {
        let steps = [0.9, 1.0, 1.1, 2.0, 1.0, 0.3, 7.5];
        let out = stream(&tone(200.0, 48000.0), |b| steps[b % steps.len()], 40, 2);
        // At step 7.5 a 200 Hz tone moves at most 0.5 * 2pi * 1500 / 48000 per frame.
        for i in TAPS..out.len() / 2 {
            assert!((out[i * 2] - out[(i - 1) * 2]).abs() < 0.11, "jump at {i}");
        }
    }
}
