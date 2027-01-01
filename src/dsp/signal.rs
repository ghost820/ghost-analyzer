use std::ops::{Div, Mul};

use num_rational::Ratio;
use num_traits::ToPrimitive;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SampleRate(Ratio<u64>);

impl SampleRate {
    pub fn new(numerator: u64, denominator: u64) -> Self {
        Self(Ratio::new(numerator, denominator))
    }

    pub fn from_hz(hz: u64) -> Self {
        Self(Ratio::from_integer(hz))
    }

    pub fn as_ratio(self) -> Ratio<u64> {
        self.0
    }

    pub fn as_u32(self) -> u32 {
        assert!(self.0.is_integer());
        u32::try_from(*self.0.numer()).unwrap()
    }

    pub fn as_f32(self) -> f32 {
        self.0.to_f32().unwrap()
    }

    pub fn as_f64(self) -> f64 {
        self.0.to_f64().unwrap()
    }
}

impl Mul<usize> for SampleRate {
    type Output = Self;

    fn mul(self, factor: usize) -> Self {
        Self(self.0 * Ratio::from_integer(factor as u64))
    }
}

impl Div<usize> for SampleRate {
    type Output = Self;

    fn div(self, factor: usize) -> Self {
        Self(self.0 / Ratio::from_integer(factor as u64))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalType {
    Real,
    Complex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalFormat {
    pub sample_rate: SampleRate,
    pub signal_type: SignalType,
    pub channels: u16,
}

impl SignalFormat {
    pub fn frame_width(self) -> usize {
        usize::from(self.channels)
            * match self.signal_type {
                SignalType::Real => 1,
                SignalType::Complex => 2,
            }
    }
}

pub fn convert_frames_floor(frames: usize, source: SampleRate, target: SampleRate) -> usize {
    let count = Ratio::from_integer(frames as u64) * (target.0 / source.0);

    usize::try_from(count.to_integer()).unwrap()
}

pub fn convert_frames_ceil(frames: usize, source: SampleRate, target: SampleRate) -> usize {
    let count = Ratio::from_integer(frames as u64) * (target.0 / source.0);

    usize::try_from(count.ceil().to_integer()).unwrap()
}
