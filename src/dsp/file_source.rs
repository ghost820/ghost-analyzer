use hound::{SampleFormat, WavReader};

pub struct FileSource {
    pub sample_rate: u32,
    pub channels: u16,
    samples: Vec<f32>,
    position: usize,
    loop_enabled: bool,
}

impl FileSource {
    pub fn new(path: &str, loop_enabled: bool) -> Self {
        let mut reader = WavReader::open(path).unwrap();
        let spec = reader.spec();

        let samples: Vec<f32> = match spec.sample_format {
            SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
            SampleFormat::Int => {
                let scale = 2.0_f32.powi(i32::from(spec.bits_per_sample) - 1);

                reader
                    .samples::<i32>()
                    .map(|s| s.unwrap() as f32 / scale)
                    .collect()
            }
        };

        Self {
            sample_rate: spec.sample_rate,
            channels: spec.channels,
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
        self.position = frame * usize::from(self.channels);
    }

    pub fn frame_count(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }

    pub fn realtime_frame_count(&self) -> Option<usize> {
        (!self.loop_enabled).then(|| self.frame_count())
    }
}
