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
    nodes: Vec<RuntimeNode>,
    buffers: Vec<f32>,
    file_taps: Vec<(usize, FileTap)>,
    plot_taps: Vec<(usize, PlotTap)>,
    block_size: usize,
    output_node: Option<usize>,
}

impl RuntimeGraph {
    pub fn new(nodes: Vec<RuntimeNode>, output_node: Option<usize>, channels: u16) -> Self {
        let block_size = BLOCK_FRAMES * usize::from(channels);
        let buffers = vec![0.0; nodes.len() * block_size];
        let file_taps = vec![];
        let plot_taps = vec![];

        Self {
            nodes,
            buffers,
            file_taps,
            plot_taps,
            block_size,
            output_node,
        }
    }

    pub fn process(&mut self, output: &mut [f32]) {
        let offset = self.output_node.unwrap() * self.block_size;

        for chunk in output.chunks_mut(self.block_size) {
            let len = chunk.len();

            self.process_block(len);

            chunk.copy_from_slice(&self.buffers[offset..offset + len]);
        }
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
                        source.process_analytical(target);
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

    pub fn has_output(&self) -> bool {
        self.output_node.is_some()
    }
}
