use std::fs::File;
use std::io::BufWriter;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hound::{SampleFormat, WavSpec, WavWriter};
use rtrb::Consumer;

pub struct FileSink {
    consumer: Consumer<f32>,
    writer: WavWriter<BufWriter<File>>,
}

impl FileSink {
    pub fn new(path: &str, sample_rate: u32, channels: u16, consumer: Consumer<f32>) -> Self {
        let spec = WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };

        Self {
            consumer,
            writer: WavWriter::create(path, spec).unwrap(),
        }
    }

    pub fn process(&mut self) -> usize {
        let count = self.consumer.slots();

        if count == 0 {
            return 0;
        }

        let chunk = self.consumer.read_chunk(count).unwrap();
        let (first, second) = chunk.as_slices();

        for &sample in first.iter().chain(second) {
            self.writer.write_sample(sample).unwrap();
        }

        chunk.commit_all();

        count
    }

    pub fn finalize(self) {
        self.writer.finalize().unwrap();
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
