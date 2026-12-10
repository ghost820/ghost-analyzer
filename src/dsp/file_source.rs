use std::fs;

use hound::{SampleFormat, WavReader};

use super::signal::{SampleRate, SignalFormat, SignalType};

pub struct FileSource {
    pub format: SignalFormat,
    samples: Vec<f32>,
    position: usize,
    loop_enabled: bool,
}

impl FileSource {
    pub fn new(path: &str, sample_rate: SampleRate, loop_enabled: bool) -> Self {
        let (format, samples) = if path.ends_with(".c32") {
            let bytes = fs::read(path).unwrap();

            let samples = bytes
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
                .collect();

            let format = SignalFormat {
                sample_rate,
                signal_type: SignalType::Complex,
                channels: 1,
            };

            (format, samples)
        } else {
            let mut reader = WavReader::open(path).unwrap();
            let spec = reader.spec();

            let samples = match spec.sample_format {
                SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
                SampleFormat::Int => {
                    let scale = 2.0_f32.powi(i32::from(spec.bits_per_sample) - 1);

                    reader
                        .samples::<i32>()
                        .map(|s| s.unwrap() as f32 / scale)
                        .collect()
                }
            };

            let format = SignalFormat {
                sample_rate: SampleRate::from_hz(spec.sample_rate.into()),
                signal_type: SignalType::Real,
                channels: spec.channels,
            };

            (format, samples)
        };

        Self {
            format,
            samples,
            position: 0,
            loop_enabled,
        }
    }

    pub fn process(&mut self, mut output: &mut [f32]) {
        if !self.loop_enabled {
            self.process_finite(output);
            return;
        }

        while !output.is_empty() {
            let count = output.len().min(self.samples.len() - self.position);
            let (head, tail) = output.split_at_mut(count);

            head.copy_from_slice(&self.samples[self.position..self.position + count]);

            self.position += count;

            if self.position == self.samples.len() {
                self.position = 0;
            }

            output = tail;
        }
    }

    pub fn process_finite(&mut self, output: &mut [f32]) {
        let start = self.position.min(self.samples.len());
        let remaining = &self.samples[start..];
        let count = output.len().min(remaining.len());

        let (signal, padding) = output.split_at_mut(count);

        signal.copy_from_slice(&remaining[..count]);
        padding.fill(0.0);

        self.position += output.len();
    }

    pub fn seek_frame(&mut self, frame: usize) {
        self.position = frame * self.format.frame_width();
    }

    pub fn frame_count(&self) -> usize {
        self.samples.len() / self.format.frame_width()
    }

    pub fn realtime_frame_count(&self) -> Option<usize> {
        (!self.loop_enabled).then(|| self.frame_count())
    }
}
