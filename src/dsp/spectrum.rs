use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use rustfft::{Fft, FftPlanner};

pub struct Spectrum {
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl Spectrum {
    pub fn new(size: usize) -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(size);

        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
        }
    }

    pub fn process(&mut self, samples: &[f32]) -> impl Iterator<Item = f32> + '_ {
        self.input.copy_from_slice(samples);

        self.fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .unwrap();

        self.output.iter().map(|bin| bin.norm())
    }

    pub fn process_normalized(&mut self, samples: &[f32]) -> impl Iterator<Item = f32> + '_ {
        let size = self.input.len();
        let scale = 1.0 / size as f32;

        self.process(samples).enumerate().map(move |(i, bin)| {
            if i == 0 || (size.is_multiple_of(2) && i == size / 2) {
                bin * scale
            } else {
                bin * scale * 2.0
            }
        })
    }
}

pub struct ComplexSpectrum {
    fft: Arc<dyn Fft<f32>>,
    buffer: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl ComplexSpectrum {
    pub fn new(size: usize) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(size);

        Self {
            buffer: vec![Complex32::default(); size],
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
        }
    }

    pub fn process(&mut self, samples: &[f32]) -> impl Iterator<Item = f32> + '_ {
        for (sample, bin) in samples.chunks_exact(2).zip(&mut self.buffer) {
            *bin = Complex32::new(sample[0], sample[1]);
        }

        self.fft
            .process_with_scratch(&mut self.buffer, &mut self.scratch);

        let (positive, negative) = self.buffer.split_at(self.buffer.len().div_ceil(2));

        negative.iter().chain(positive).map(|bin| bin.norm())
    }

    pub fn process_normalized(&mut self, samples: &[f32]) -> impl Iterator<Item = f32> + '_ {
        let scale = 1.0 / self.buffer.len() as f32;

        self.process(samples).map(move |bin| bin * scale)
    }
}
