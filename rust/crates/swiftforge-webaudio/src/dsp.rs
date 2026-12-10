//! The two pieces of signal processing the audio graph needs, kept away from
//! the DOM binding: an oscillator's waveform, and the FFT an `AnalyserNode`
//! answers with.
//!
//! The window is the Blackman window the Web Audio spec names for
//! `AnalyserNode`: without it a steady tone smears across neighbouring bins and
//! "the peak is at the oscillator's frequency" stops being a checkable fact.

use std::f64::consts::TAU;

/// The periodic waveforms `OscillatorNode.type` may name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wave {
    Sine,
    Square,
    Sawtooth,
    Triangle,
}

impl Wave {
    /// The wave a `type` string names; an unknown name is the default (sine),
    /// as the spec's `type` setter does.
    pub(crate) fn from_name(name: &str) -> Wave {
        match name {
            "square" => Wave::Square,
            "sawtooth" => Wave::Sawtooth,
            "triangle" => Wave::Triangle,
            _ => Wave::Sine,
        }
    }

    /// The name `OscillatorNode.type` reports for this wave.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Wave::Sine => "sine",
            Wave::Square => "square",
            Wave::Sawtooth => "sawtooth",
            Wave::Triangle => "triangle",
        }
    }

    /// The sample at `phase`, a value in turns (`0.0..1.0`), with peak
    /// amplitude 1.0.
    pub(crate) fn sample(self, phase: f64) -> f64 {
        let p = phase.fract();
        match self {
            Wave::Sine => (TAU * p).sin(),
            Wave::Square => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Wave::Sawtooth => 2.0 * p - 1.0,
            Wave::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
        }
    }
}

/// Normalised magnitude of bins `0..n/2` for `samples` (real input, `n` a power
/// of two). A full-scale sine answers about 1.0 in the bin that holds it.
pub(crate) fn magnitudes(samples: &[f32], n: usize) -> Vec<f64> {
    let mut re = vec![0.0f64; n];
    let mut im = vec![0.0f64; n];
    for (i, slot) in re.iter_mut().enumerate() {
        let s = if i < samples.len() {
            f64::from(samples[i])
        } else {
            0.0
        };
        let t = i as f64 / n as f64;
        let window = 0.42 - 0.5 * (TAU * t).cos() + 0.08 * (2.0 * TAU * t).cos();
        *slot = s * window;
    }
    fft(&mut re, &mut im);
    (0..n / 2)
        .map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() / (n as f64 / 2.0))
        .collect()
}

/// In-place iterative radix-2 FFT. `re` and `im` must have the same length,
/// a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    if n <= 1 {
        return;
    }
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = ((angle * k as f64).cos(), (angle * k as f64).sin());
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * wr - im[b] * wi;
                let ti = re[b] * wi + im[b] * wr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sine_lands_in_the_bin_that_holds_its_frequency() {
        let n = 2048;
        let rate = 44100.0;
        let samples: Vec<f32> = (0..n)
            .map(|i| (TAU * 440.0 * i as f64 / rate).sin() as f32)
            .collect();
        let mags = magnitudes(&samples, n);
        let peak = (1..mags.len())
            .max_by(|a, b| mags[*a].partial_cmp(&mags[*b]).unwrap())
            .unwrap();
        let hz = peak as f64 * rate / n as f64;
        assert!(
            (hz - 440.0).abs() < 30.0,
            "the peak sits at {hz} Hz, not 440"
        );
        // A Blackman window divides the peak by its coherent gain (0.42), so a
        // full-scale sine answers about 0.42 * 0.5, not 0.5.
        assert!(mags[peak] > 0.1, "a full-scale sine answers {}", mags[peak]);
    }

    #[test]
    fn an_empty_window_has_no_energy() {
        let mags = magnitudes(&[], 64);
        assert_eq!(mags.len(), 32);
        assert!(mags.iter().all(|m| *m == 0.0), "silence has energy");
    }
}
