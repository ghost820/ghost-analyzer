use super::conversion;
use super::file_source::FileSource;
use super::file_tap::FileTap;
use super::gain::Gain;
use super::generator::Generator;
use super::plot_tap::{PLOT_SAMPLES, PlotTap};
use super::signal::SignalFormat;
use super::sum;

const BLOCK_FRAMES: usize = 256;

pub struct RuntimeNode {
    pub first_output: usize,
    pub operation: RuntimeOperation,
}

pub enum RuntimeOperation {
    Generator(Generator),
    FileSource(FileSource),
    RealToComplex { i: usize, q: usize },
    ComplexToReal { input: usize },
    Sum { a: usize, b: usize },
    Gain { input: usize, gain: Gain },
}

struct BufferLayout {
    offset: usize,
    frame_width: usize,
}

pub struct RuntimeGraph {
    nodes: Vec<RuntimeNode>,
    buffers: Vec<f32>,
    buffer_layouts: Vec<BufferLayout>,
    input_to_buffer: Vec<usize>,
    file_taps: Vec<(usize, FileTap)>,
    plot_taps: Vec<(usize, PlotTap)>,
    output_node: Option<usize>,
    remaining_frames: Option<usize>,
}

impl RuntimeGraph {
    pub fn new(
        nodes: Vec<RuntimeNode>,
        buffer_formats: &[SignalFormat],
        input_to_buffer: Vec<usize>,
        output_node: Option<usize>,
    ) -> Self {
        let mut buffer_layouts = Vec::with_capacity(buffer_formats.len());
        let mut offset = 0;

        for &format in buffer_formats {
            let layout = BufferLayout {
                offset,
                frame_width: format.frame_width(),
            };

            offset += BLOCK_FRAMES * layout.frame_width;
            buffer_layouts.push(layout);
        }

        let buffers = vec![0.0; offset];
        let file_taps = vec![];
        let plot_taps = vec![];

        let remaining_frames = if output_node.is_some() {
            nodes.iter().try_fold(0, |max_frames, node| {
                let count = match &node.operation {
                    RuntimeOperation::Generator(generator) => generator.realtime_frame_count(),
                    RuntimeOperation::FileSource(source) => source.realtime_frame_count(),
                    _ => return Some(max_frames),
                }?;

                Some(max_frames.max(count))
            })
        } else {
            None
        };

        Self {
            nodes,
            buffers,
            buffer_layouts,
            input_to_buffer,
            file_taps,
            plot_taps,
            output_node,
            remaining_frames,
        }
    }

    pub fn process(&mut self, output: &mut [f32]) {
        let layout = &self.buffer_layouts[self.output_node.unwrap()];
        let offset = layout.offset;
        let frame_width = layout.frame_width;
        let block_size = BLOCK_FRAMES * frame_width;

        for chunk in output.chunks_mut(block_size) {
            let frames = self.process_frames(chunk.len() / frame_width, false);
            let len = frames * frame_width;

            let (signal, padding) = chunk.split_at_mut(len);

            signal.copy_from_slice(&self.buffers[offset..offset + len]);
            padding.fill(0.0);
        }
    }

    pub fn process_next_block(&mut self) {
        self.process_frames(BLOCK_FRAMES, true);
    }

    fn process_frames(&mut self, frames: usize, blocking: bool) -> usize {
        let count = match &mut self.remaining_frames {
            Some(remaining) => {
                let count = frames.min(*remaining);
                *remaining -= count;
                count
            }
            None => frames,
        };

        if count != 0 {
            if blocking {
                for (input, tap) in &self.file_taps {
                    let len = count * self.buffer_layouts[*input].frame_width;
                    tap.wait_for_space(len);
                }
            }

            self.process_block(count);
        }

        count
    }

    pub fn process_window(&mut self, frame: usize) {
        self.seek_frame(frame);

        for _ in 0..PLOT_SAMPLES / BLOCK_FRAMES {
            self.process_block(BLOCK_FRAMES);
        }
    }

    pub fn process_block(&mut self, frames: usize) {
        for node in &mut self.nodes {
            let layout = &self.buffer_layouts[node.first_output];
            let offset = layout.offset;
            let len = frames * layout.frame_width;

            let (previous, current) = self.buffers.split_at_mut(offset);
            let target = &mut current[..len];

            match &mut node.operation {
                RuntimeOperation::Generator(generator) => {
                    if self.output_node.is_some() {
                        generator.process(target);
                    } else {
                        generator.process_analytical(target);
                    }
                }
                RuntimeOperation::FileSource(source) => {
                    if self.output_node.is_some() {
                        source.process(target);
                    } else {
                        source.process_finite(target);
                    }
                }
                RuntimeOperation::RealToComplex { i, q } => {
                    let i = self.buffer_layouts[self.input_to_buffer[*i]].offset;
                    let q = self.buffer_layouts[self.input_to_buffer[*q]].offset;

                    conversion::real_to_complex(
                        &previous[i..i + frames],
                        &previous[q..q + frames],
                        target,
                    );
                }
                RuntimeOperation::ComplexToReal { input } => {
                    let input_offset = self.buffer_layouts[self.input_to_buffer[*input]].offset;
                    let q_offset = self.buffer_layouts[node.first_output + 1].offset;

                    let (i, q) = current.split_at_mut(q_offset - offset);

                    conversion::complex_to_real(
                        &previous[input_offset..input_offset + frames * 2],
                        &mut i[..len],
                        &mut q[..len],
                    );
                }
                RuntimeOperation::Sum { a, b } => {
                    let a = self.buffer_layouts[self.input_to_buffer[*a]].offset;
                    let b = self.buffer_layouts[self.input_to_buffer[*b]].offset;

                    sum::process(&previous[a..a + len], &previous[b..b + len], target);
                }
                RuntimeOperation::Gain { input, gain } => {
                    let offset = self.buffer_layouts[self.input_to_buffer[*input]].offset;
                    gain.process(&previous[offset..offset + len], target);
                }
            }
        }

        for (input, tap) in &mut self.file_taps {
            let layout = &self.buffer_layouts[*input];
            let len = frames * layout.frame_width;

            tap.process(&self.buffers[layout.offset..layout.offset + len]);
        }

        for (input, tap) in &mut self.plot_taps {
            let layout = &self.buffer_layouts[*input];
            let len = frames * layout.frame_width;

            tap.process(&self.buffers[layout.offset..layout.offset + len]);
        }
    }

    pub fn seek_frame(&mut self, frame: usize) {
        for node in &mut self.nodes {
            match &mut node.operation {
                RuntimeOperation::Generator(generator) => generator.seek_frame(frame),
                RuntimeOperation::FileSource(source) => source.seek_frame(frame),
                _ => {}
            }
        }
    }

    pub fn add_file_tap(&mut self, input: usize, tap: FileTap) {
        self.file_taps.push((input, tap));
    }

    pub fn add_plot_tap(&mut self, input: usize, tap: PlotTap) {
        self.plot_taps.push((input, tap));
    }

    pub fn max_window_start(&self) -> usize {
        self.nodes
            .iter()
            .filter_map(|node| match &node.operation {
                RuntimeOperation::Generator(generator) => Some(generator.frame_count()),
                RuntimeOperation::FileSource(source) => Some(source.frame_count()),
                _ => None,
            })
            .max()
            .unwrap()
            .next_multiple_of(PLOT_SAMPLES)
            .saturating_sub(PLOT_SAMPLES)
    }

    pub fn is_finished(&self) -> bool {
        self.remaining_frames == Some(0)
    }

    pub fn has_output(&self) -> bool {
        self.output_node.is_some()
    }
}
