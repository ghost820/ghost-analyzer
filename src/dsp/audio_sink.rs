use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Stream, StreamConfig};

pub struct AudioSink {
    _stream: Stream,
    finished: Arc<AtomicBool>,
}

impl AudioSink {
    pub fn start(
        sample_rate: u32,
        channels: u16,
        mut process: impl FnMut(&mut [f32]) -> bool + Send + 'static,
    ) -> Self {
        let host = cpal::default_host();
        let device = host.default_output_device().unwrap();

        let config = StreamConfig {
            channels,
            sample_rate,
            buffer_size: BufferSize::Default,
        };

        let finished = Arc::new(AtomicBool::new(false));
        let callback_finished = finished.clone();
        let mut playback_end = None;

        // TODO: log() instead of println.
        let stream = device
            .build_output_stream(
                config,
                move |output: &mut [f32], info| {
                    let timestamp = info.timestamp();

                    if let Some(end) = playback_end {
                        output.fill(0.0);

                        if timestamp.callback >= end {
                            callback_finished.store(true, Ordering::Relaxed);
                        }

                        return;
                    }

                    if process(output) {
                        let frames = output.len() / usize::from(channels);
                        let duration =
                            Duration::from_secs_f64(frames as f64 / f64::from(sample_rate));

                        playback_end = Some(timestamp.playback + duration);
                    }
                },
                |err| eprintln!("{err}"),
                None,
            )
            .unwrap();

        stream.play().unwrap();

        Self {
            _stream: stream,
            finished,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }
}
