use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use biquad::{Biquad, Coefficients, DirectForm1, Q_BUTTERWORTH_F32, ToHertz, Type};

use super::signal::{SampleRate, SignalFormat};

pub struct LowPassFilterParams {
    cutoff_frequency: AtomicU32,
}

impl LowPassFilterParams {
    pub fn new(cutoff_frequency: f32) -> Self {
        Self {
            cutoff_frequency: AtomicU32::new(cutoff_frequency.to_bits()),
        }
    }

    pub fn cutoff_frequency(&self) -> f32 {
        f32::from_bits(self.cutoff_frequency.load(Ordering::Relaxed))
    }

    pub fn set_cutoff_frequency(&self, value: f32) {
        self.cutoff_frequency
            .store(value.to_bits(), Ordering::Relaxed);
    }
}

pub struct LowPassFilter {
    params: Arc<LowPassFilterParams>,
    sample_rate: SampleRate,
    cutoff_frequency: f32,
    filters: Vec<DirectForm1<f32>>,
}

impl LowPassFilter {
    pub fn new(format: SignalFormat, params: Arc<LowPassFilterParams>) -> Self {
        let cutoff_frequency = params.cutoff_frequency();
        let coefficients = lpf_coefficients(format.sample_rate, cutoff_frequency);

        Self {
            params,
            sample_rate: format.sample_rate,
            cutoff_frequency,
            filters: vec![DirectForm1::new(coefficients); format.frame_width()],
        }
    }

    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        let cutoff_frequency = self.params.cutoff_frequency();

        if cutoff_frequency != self.cutoff_frequency {
            let coefficients = lpf_coefficients(self.sample_rate, cutoff_frequency);

            for filter in &mut self.filters {
                filter.update_coefficients(coefficients);
            }

            self.cutoff_frequency = cutoff_frequency;
        }

        let frame_width = self.filters.len();

        for (input, output) in input
            .chunks_exact(frame_width)
            .zip(output.chunks_exact_mut(frame_width))
        {
            for ((input, output), filter) in input.iter().zip(output).zip(&mut self.filters) {
                *output = filter.run(*input);
            }
        }
    }

    pub fn reset_state(&mut self) {
        for filter in &mut self.filters {
            filter.reset_state();
        }
    }
}

fn lpf_coefficients(sample_rate: SampleRate, cutoff_frequency: f32) -> Coefficients<f32> {
    Coefficients::from_params(
        Type::LowPass,
        sample_rate.as_f32().hz(),
        cutoff_frequency.hz(),
        Q_BUTTERWORTH_F32,
    )
    .unwrap()
}
