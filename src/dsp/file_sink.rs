use std::fs::File;
use std::io::{BufWriter, Write};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hound::{SampleFormat, WavSpec, WavWriter};
use rtrb::Consumer;

use super::signal::{SignalFormat, SignalType};

pub struct FileSink {
    consumer: Consumer<f32>,
    writer: FileWriter,
}

enum FileWriter {
    Wav(WavWriter<BufWriter<File>>),
    Complex(BufWriter<File>),
}

impl FileSink {
    pub fn new(
        path: &str,
        sample_rate: u32,
        format: SignalFormat,
        consumer: Consumer<f32>,
    ) -> Self {
        let writer = match format.signal_type {
            SignalType::Real => {
                let spec = WavSpec {
                    channels: format.channels,
                    sample_rate,
                    bits_per_sample: 32,
                    sample_format: SampleFormat::Float,
                };

                FileWriter::Wav(WavWriter::create(path, spec).unwrap())
            }
            SignalType::Complex => FileWriter::Complex(BufWriter::new(File::create(path).unwrap())),
        };

        Self { consumer, writer }
    }

    pub fn process(&mut self) -> usize {
        let count = self.consumer.slots();

        if count == 0 {
            return 0;
        }

        let chunk = self.consumer.read_chunk(count).unwrap();
        let (first, second) = chunk.as_slices();

        match &mut self.writer {
            FileWriter::Wav(writer) => {
                for &sample in first.iter().chain(second) {
                    writer.write_sample(sample).unwrap();
                }
            }
            FileWriter::Complex(writer) => {
                for &sample in first.iter().chain(second) {
                    writer.write_all(&sample.to_le_bytes()).unwrap();
                }
            }
        }

        chunk.commit_all();

        count
    }

    pub fn finalize(self) {
        match self.writer {
            FileWriter::Wav(writer) => {
                writer.finalize().unwrap();
            }
            FileWriter::Complex(mut writer) => {
                writer.flush().unwrap();
            }
        }
    }
}

pub struct FileSinkThread {
    handle: Option<JoinHandle<()>>,
}

impl FileSinkThread {
    pub fn start(mut sinks: Vec<FileSink>) -> Self {
        let handle = if sinks.is_empty() {
            None
        } else {
            Some(thread::spawn(move || {
                loop {
                    let finished = sinks.iter().all(|sink| sink.consumer.is_abandoned());

                    let count: usize = sinks.iter_mut().map(FileSink::process).sum();

                    if finished {
                        break;
                    }

                    if count == 0 {
                        thread::sleep(Duration::from_millis(1));
                    }
                }

                for sink in sinks {
                    sink.finalize();
                }
            }))
        };

        Self { handle }
    }
}

impl Drop for FileSinkThread {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
    }
}
