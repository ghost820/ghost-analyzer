use std::ops::Range;

use triple_buffer::{Input, Output};

use super::signal::{SignalFormat, SignalType};

pub const PLOT_SAMPLES: usize = 1024;

pub type PlotReader = Output<Vec<f32>>;

pub struct PlotTap {
    producer: Input<Vec<f32>>,
    position: usize,
    window: Option<Range<usize>>,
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
                window: None,
                frame_width: format.frame_width(),
                sample_width,
            },
            consumer,
        )
    }

    pub fn process(&mut self, input: &[f32]) {
        let input = match &mut self.window {
            Some(window) => {
                let frames = input.len() / self.frame_width;

                let start = window.start.min(frames);
                let end = window.end.min(frames);

                window.start = window.start.saturating_sub(frames);
                window.end = window.end.saturating_sub(frames);

                &input[start * self.frame_width..end * self.frame_width]
            }
            None => input,
        };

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

    pub fn capture_window(&mut self, start: usize) {
        self.position = 0;
        self.window = Some(start..start + PLOT_SAMPLES);
    }
}
