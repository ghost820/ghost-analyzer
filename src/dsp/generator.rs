use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};

use super::signal::{SignalFormat, SignalType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Waveform {
    Sine,
    Impulse,
    Step,
}

pub struct GeneratorParams {
    waveform: AtomicU8,
    amplitude: AtomicU32,
    frequency: AtomicU32,
    phase: AtomicU32,
    number_of_samples: AtomicUsize,
}

impl GeneratorParams {
    pub fn new(amplitude: f32, frequency: f32, phase: f32, number_of_samples: usize) -> Self {
        Self {
            waveform: AtomicU8::new(Waveform::Sine as u8),
            amplitude: AtomicU32::new(amplitude.to_bits()),
            frequency: AtomicU32::new(frequency.to_bits()),
            phase: AtomicU32::new(phase.to_bits()),
            number_of_samples: AtomicUsize::new(number_of_samples),
        }
    }

    pub fn waveform(&self) -> Waveform {
        match self.waveform.load(Ordering::Relaxed) {
            0 => Waveform::Sine,
            1 => Waveform::Impulse,
            2 => Waveform::Step,
            _ => unreachable!(),
        }
    }

    pub fn set_waveform(&self, value: Waveform) {
        self.waveform.store(value as u8, Ordering::Relaxed);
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
    pub format: SignalFormat,
    params: Arc<GeneratorParams>,
    phase: f32,
    position: usize,
    realtime_frame_count: Option<usize>,
}

impl Generator {
    pub fn new(format: SignalFormat, params: Arc<GeneratorParams>, loop_enabled: bool) -> Self {
        let realtime_frame_count = (!loop_enabled).then(|| params.number_of_samples());

        Self {
            format,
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

        let step = TAU * frequency / self.format.sample_rate.as_f32();

        let frame_width = self.format.frame_width();
        let frames = output.len() / frame_width;

        let count = match self.realtime_frame_count {
            Some(limit) => frames.min(limit.saturating_sub(self.position)),
            None => frames,
        };

        let (signal, padding) = output.split_at_mut(count * frame_width);

        let waveform = self.params.waveform();

        if waveform == Waveform::Sine {
            for frame in signal.chunks_exact_mut(frame_width) {
                let theta = self.phase + phase;

                match self.format.signal_type {
                    SignalType::Real => {
                        frame.fill(amplitude * theta.sin());
                    }
                    SignalType::Complex => {
                        let (sin, cos) = theta.sin_cos();

                        frame[0] = amplitude * cos;
                        frame[1] = amplitude * sin;
                    }
                }

                self.phase = (self.phase + step).rem_euclid(TAU);
            }
        } else {
            self.process_non_sine(waveform, amplitude, signal);
        }

        padding.fill(0.0);

        self.position += count;
    }

    pub fn process_analytical(&mut self, output: &mut [f32]) {
        let amplitude = self.params.amplitude();
        let frequency = self.params.frequency() as f64;
        let phase = self.params.phase() as f64;

        let step = std::f64::consts::TAU * frequency / self.format.sample_rate.as_f64();

        let frame_width = self.format.frame_width();
        let frames = output.len() / frame_width;
        let count = frames.min(self.frame_count().saturating_sub(self.position));

        let (signal, padding) = output.split_at_mut(count * frame_width);

        let waveform = self.params.waveform();

        if waveform == Waveform::Sine {
            for (i, frame) in signal.chunks_exact_mut(frame_width).enumerate() {
                let n = (self.position + i) as f64;
                let theta = step * n + phase;

                match self.format.signal_type {
                    SignalType::Real => {
                        frame.fill(amplitude * theta.sin() as f32);
                    }
                    SignalType::Complex => {
                        let (sin, cos) = theta.sin_cos();

                        frame[0] = amplitude * cos as f32;
                        frame[1] = amplitude * sin as f32;
                    }
                }
            }
        } else {
            self.process_non_sine(waveform, amplitude, signal);
        }

        padding.fill(0.0);

        self.position += frames;
    }

    fn process_non_sine(&self, waveform: Waveform, amplitude: f32, output: &mut [f32]) {
        let frame_width = self.format.frame_width();

        let active_len = match waveform {
            Waveform::Impulse if self.position == 0 => frame_width.min(output.len()),
            Waveform::Impulse => 0,
            Waveform::Step => output.len(),
            Waveform::Sine => unreachable!(),
        };

        let (active, padding) = output.split_at_mut(active_len);

        match self.format.signal_type {
            SignalType::Real => active.fill(amplitude),
            SignalType::Complex => {
                for frame in active.chunks_exact_mut(frame_width) {
                    frame[0] = amplitude;
                    frame[1] = 0.0;
                }
            }
        }

        padding.fill(0.0);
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
