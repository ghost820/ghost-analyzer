use super::file_source::FileSource;
use super::file_tap::FileTap;
use super::gain::Gain;
use super::generator::Generator;
use super::plot_tap::{PLOT_SAMPLES, PlotTap};
use super::sum;

const BLOCK_FRAMES: usize = 256;

pub enum RuntimeNode {
    Generator(Generator),
    FileSource(FileSource),
    Sum { a: usize, b: usize },
    Gain { input: usize, gain: Gain },
}

pub struct RuntimeGraph {
    channels: usize,
    nodes: Vec<RuntimeNode>,
    buffers: Vec<f32>,
    file_taps: Vec<(usize, FileTap)>,
    plot_taps: Vec<(usize, PlotTap)>,
    block_size: usize,
    output_node: Option<usize>,
    remaining_frames: Option<usize>,
}

impl RuntimeGraph {
    pub fn new(nodes: Vec<RuntimeNode>, output_node: Option<usize>, channels: u16) -> Self {
        let block_size = BLOCK_FRAMES * usize::from(channels);
        let buffers = vec![0.0; nodes.len() * block_size];
        let file_taps = vec![];
        let plot_taps = vec![];

        let remaining_frames = if output_node.is_some() {
            nodes.iter().try_fold(0, |max_frames, node| {
                let count = match node {
                    RuntimeNode::Generator(generator) => generator.realtime_frame_count(),
                    RuntimeNode::FileSource(source) => source.realtime_frame_count(),
                    _ => return Some(max_frames),
                }?;

                Some(max_frames.max(count))
            })
        } else {
            None
        };

        Self {
            channels: usize::from(channels),
            nodes,
            buffers,
            file_taps,
            plot_taps,
            block_size,
            output_node,
            remaining_frames,
        }
    }

    pub fn process(&mut self, output: &mut [f32]) {
        let offset = self.output_node.unwrap() * self.block_size;

        for chunk in output.chunks_mut(self.block_size) {
            let len = self.process_frames(chunk.len() / self.channels, false);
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

        let len = count * self.channels;

        if len != 0 {
            if blocking {
                for (_, tap) in &self.file_taps {
                    tap.wait_for_space(len);
                }
            }

            self.process_block(len);
        }

        len
    }

    pub fn process_window(&mut self, frame: usize) {
        self.seek_frame(frame);

        for _ in 0..PLOT_SAMPLES / BLOCK_FRAMES {
            self.process_block(self.block_size);
        }
    }

    pub fn process_block(&mut self, len: usize) {
        for (index, node) in self.nodes.iter_mut().enumerate() {
            let offset = index * self.block_size;
            let (previous, current) = self.buffers.split_at_mut(offset);
            let target = &mut current[..len];

            match node {
                RuntimeNode::Generator(generator) => {
                    if self.output_node.is_some() {
                        generator.process(target);
                    } else {
                        generator.process_analytical(target);
                    }
                }
                RuntimeNode::FileSource(source) => {
                    if self.output_node.is_some() {
                        source.process(target);
                    } else {
                        source.process_finite(target);
                    }
                }
                RuntimeNode::Sum { a, b } => {
                    let a = *a * self.block_size;
                    let b = *b * self.block_size;

                    sum::process(&previous[a..a + len], &previous[b..b + len], target);
                }
                RuntimeNode::Gain { input, gain } => {
                    let offset = *input * self.block_size;
                    gain.process(&previous[offset..offset + len], target);
                }
            }
        }

        for (input, tap) in &mut self.file_taps {
            let offset = *input * self.block_size;
            tap.process(&self.buffers[offset..offset + len]);
        }

        for (input, tap) in &mut self.plot_taps {
            let offset = *input * self.block_size;
            tap.process(&self.buffers[offset..offset + len]);
        }
    }

    pub fn seek_frame(&mut self, frame: usize) {
        for node in &mut self.nodes {
            match node {
                RuntimeNode::Generator(generator) => generator.seek_frame(frame),
                RuntimeNode::FileSource(source) => source.seek_frame(frame),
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
            .filter_map(|node| match node {
                RuntimeNode::Generator(generator) => Some(generator.frame_count()),
                RuntimeNode::FileSource(source) => Some(source.frame_count()),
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
