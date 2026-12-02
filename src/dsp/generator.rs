use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub struct GeneratorParams {
    amplitude: AtomicU32,
    frequency: AtomicU32,
    phase: AtomicU32,
    number_of_samples: AtomicUsize,
}

impl GeneratorParams {
    pub fn new(amplitude: f32, frequency: f32, phase: f32, number_of_samples: usize) -> Self {
        Self {
            amplitude: AtomicU32::new(amplitude.to_bits()),
            frequency: AtomicU32::new(frequency.to_bits()),
            phase: AtomicU32::new(phase.to_bits()),
            number_of_samples: AtomicUsize::new(number_of_samples),
        }
    }

    pub fn amplitude(&self) -> f32 {
        f32::from_bits(self.amplitude.load(Ordering::Relaxed))
    }

    pub fn set_amplitude(&self, value: f32) {
        self.amplitude.store(value.to_bits(), Ordering::Relaxed);
    }

    pub fn frequency(&self) -> f32 {
        f32::from_bits(self.frequency.load(Ordering::Relaxed))
    }

    pub fn set_frequency(&self, value: f32) {
        self.frequency.store(value.to_bits(), Ordering::Relaxed);
    }

    pub fn phase(&self) -> f32 {
        f32::from_bits(self.phase.load(Ordering::Relaxed))
    }

    pub fn set_phase(&self, value: f32) {
        self.phase.store(value.to_bits(), Ordering::Relaxed);
    }

    pub fn number_of_samples(&self) -> usize {
        self.number_of_samples.load(Ordering::Relaxed)
    }

    pub fn set_number_of_samples(&self, value: usize) {
        self.number_of_samples.store(value, Ordering::Relaxed);
    }
}

pub struct Generator {
    pub sample_rate: u32,
    pub channels: u16,
    params: Arc<GeneratorParams>,
    phase: f32,
    position: usize,
    realtime_frame_count: Option<usize>,
}

impl Generator {
    pub fn new(
        sample_rate: u32,
        channels: u16,
        params: Arc<GeneratorParams>,
        loop_enabled: bool,
    ) -> Self {
        let realtime_frame_count = (!loop_enabled).then(|| params.number_of_samples());

        Self {
            sample_rate,
            channels,
            params,
            phase: 0.0,
            position: 0,
            realtime_frame_count,
        }
    }

    pub fn process(&mut self, output: &mut [f32]) {
        let amplitude = self.params.amplitude();
        let frequency = self.params.frequency();
        let phase = self.params.phase();

        let step = TAU * frequency / self.sample_rate as f32;

        let channels = usize::from(self.channels);
        let frames = output.len() / channels;

        let count = match self.realtime_frame_count {
            Some(limit) => {
                let count = frames.min(limit.saturating_sub(self.position));
                self.position += count;
                count
            }
            None => frames,
        };

        let (signal, padding) = output.split_at_mut(count * channels);

        for frame in signal.chunks_exact_mut(channels) {
            let sample = amplitude * (self.phase + phase).sin();

            frame.fill(sample);

            self.phase = (self.phase + step).rem_euclid(TAU);
        }

        padding.fill(0.0);
    }

    pub fn process_analytical(&mut self, output: &mut [f32]) {
        let amplitude = self.params.amplitude();
        let frequency = self.params.frequency() as f64;
        let phase = self.params.phase() as f64;

        let step = std::f64::consts::TAU * frequency / self.sample_rate as f64;

        let channels = usize::from(self.channels);
        let frames = output.len() / channels;
        let count = frames.min(self.frame_count().saturating_sub(self.position));

        let (signal, padding) = output.split_at_mut(count * channels);

        for (i, frame) in signal.chunks_exact_mut(channels).enumerate() {
            let n = (self.position + i) as f64;
            let sample = amplitude * (step * n + phase).sin() as f32;

            frame.fill(sample);
        }

        padding.fill(0.0);

        self.position += frames;
    }

    pub fn seek_frame(&mut self, frame: usize) {
        self.position = frame;
    }

    pub fn frame_count(&self) -> usize {
        self.params.number_of_samples()
    }

    pub fn realtime_frame_count(&self) -> Option<usize> {
        self.realtime_frame_count
    }
}
