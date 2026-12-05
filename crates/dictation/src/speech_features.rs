use anyhow::{Result, anyhow};
use realfft::{RealFftPlanner, RealToComplex};
use std::{f32::consts::PI, sync::Arc};

const FFT_SIZE: usize = 512;
const WINDOW: usize = 400;
const HOP: usize = 160;
const BINS: usize = FFT_SIZE / 2 + 1;
pub(super) const BANDS: usize = 128;

pub(super) struct SpeechFeatures {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    mel: Vec<f32>,
}

impl SpeechFeatures {
    pub(super) fn new() -> Self {
        Self {
            fft: RealFftPlanner::new().plan_fft_forward(FFT_SIZE),
            window: (0..WINDOW)
                .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (WINDOW - 1) as f32).cos())
                .collect(),
            mel: mel_filterbank(),
        }
    }

    pub(super) fn extract(&self, samples: Vec<f32>) -> Result<Vec<f32>> {
        let frames = samples.len() / HOP;
        let mut padded = vec![0.0; FFT_SIZE / 2];
        padded.extend(samples.first());
        padded.extend(samples.windows(2).map(|pair| pair[1] - 0.97 * pair[0]));
        padded.resize(padded.len() + FFT_SIZE / 2, 0.0);
        if frames == 0 {
            return Ok(Vec::new());
        }
        let mut power = vec![0.; BINS * frames];
        let mut input = self.fft.make_input_vec();
        let mut output = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        let offset = (FFT_SIZE - WINDOW) / 2;
        for frame in 0..frames {
            input.fill(0.0);
            let start = frame * HOP + offset;
            for ((value, sample), weight) in input[offset..]
                .iter_mut()
                .zip(&padded[start..])
                .zip(&self.window)
            {
                *value = sample * weight;
            }
            self.fft
                .process_with_scratch(&mut input, &mut output, &mut scratch)
                .map_err(|error| anyhow!("FFT failed: {error}"))?;
            for (frequency, bin) in output.iter().enumerate() {
                power[frequency * frames + frame] = bin.norm_sqr();
            }
        }

        let mut features = vec![0.; BANDS * frames];
        // The three disjoint row-major buffers have shapes [BANDS, BINS], [BINS, frames], and [BANDS, frames].
        unsafe {
            matrixmultiply::sgemm(
                BANDS,
                BINS,
                frames,
                1.,
                self.mel.as_ptr(),
                BINS as isize,
                1,
                power.as_ptr(),
                frames as isize,
                1,
                0.,
                features.as_mut_ptr(),
                frames as isize,
                1,
            );
        }
        for band in features.chunks_exact_mut(frames) {
            for value in &mut *band {
                *value = (*value + 2.0f32.powi(-24)).ln();
            }
            if frames > 1 {
                let mean = band.iter().sum::<f32>() / frames as f32;
                let variance = band.iter().map(|value| (value - mean).powi(2)).sum::<f32>()
                    / (frames - 1) as f32;
                let deviation = variance.sqrt() + 1e-5;
                for value in band {
                    *value = (*value - mean) / deviation;
                }
            }
        }
        Ok(features)
    }
}

fn mel_filterbank() -> Vec<f32> {
    const SPACING: f64 = 200.0 / 3.0;
    const LOG_STEP: f64 = 0.06875177742094912;
    const LOG_START: f64 = 1000.0 / SPACING;
    let sample_rate = crate::resample::MODEL_SAMPLE_RATE as f64;
    let max_mel = LOG_START + (sample_rate / 2000.0).ln() / LOG_STEP;
    let points: Vec<_> = (0..BANDS + 2)
        .map(|index| {
            let mel = max_mel * index as f64 / (BANDS + 1) as f64;
            if mel < LOG_START {
                mel * SPACING
            } else {
                1000.0 * ((mel - LOG_START) * LOG_STEP).exp()
            }
        })
        .collect();
    let mut filters = Vec::with_capacity(BANDS * BINS);
    for frequencies in points.windows(3) {
        let (low, middle, high) = (frequencies[0], frequencies[1], frequencies[2]);
        for bin in 0..BINS {
            let frequency = bin as f64 * sample_rate / FFT_SIZE as f64;
            let lower = (frequency - low) / (middle - low);
            let upper = (high - frequency) / (high - middle);
            filters.push(0.0f64.max(lower.min(upper)) as f32 * (2.0 / (high - low)) as f32);
        }
    }
    filters
}

#[test]
fn extracted_bands_match_the_parakeet_preprocessor() -> Result<()> {
    let samples = (0..3200)
        .map(|index| (index * 47 % 113) as f32 / 56. - 1.)
        .collect();
    let features = SpeechFeatures::new().extract(samples)?;
    let frames = 20;
    assert_eq!(features.len(), BANDS * frames);
    for (band, frame, reference) in [
        (2, 0, 4.1004624),
        (15, 7, -0.65012157),
        (64, 10, 0.28067985),
        (82, 14, 0.22339663),
        (127, 19, 0.18524855),
    ] {
        let actual = features[band * frames + frame];
        assert!(
            (actual - reference).abs() < 0.002,
            "band {band}, frame {frame}: {actual}"
        );
    }
    Ok(())
}
