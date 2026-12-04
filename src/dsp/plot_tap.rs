use triple_buffer::{Input, Output};

use super::signal::{SignalFormat, SignalType};

pub const PLOT_SAMPLES: usize = 1024;

pub type PlotReader = Output<Vec<f32>>;

pub struct PlotTap {
    producer: Input<Vec<f32>>,
    position: usize,
    frame_width: usize,
    sample_width: usize,
}

impl PlotTap {
    pub fn new(format: SignalFormat) -> (Self, PlotReader) {
        let sample_width = match format.signal_type {
            SignalType::Real => 1,
            SignalType::Complex => 2,
        };

        let (producer, consumer) =
            triple_buffer::triple_buffer(&vec![0.0; PLOT_SAMPLES * sample_width]);

        (
            Self {
                producer,
                position: 0,
                frame_width: format.frame_width(),
                sample_width,
            },
            consumer,
        )
    }

    pub fn process(&mut self, input: &[f32]) {
        for frame in input.chunks_exact(self.frame_width) {
            let offset = self.position * self.sample_width;

            self.producer.input_buffer_mut()[offset..offset + self.sample_width]
                .copy_from_slice(&frame[..self.sample_width]);

            self.position += 1;

            if self.position == PLOT_SAMPLES {
                self.producer.publish();
                self.position = 0;
            }
        }
    }
}
