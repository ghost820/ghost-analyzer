#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalType {
    Real,
    Complex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalFormat {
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
