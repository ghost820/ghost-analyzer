use std::ops::Range;

use num_rational::Ratio;

use super::conversion;
use super::file_source::FileSource;
use super::file_tap::FileTap;
use super::filter::LowPassFilter;
use super::gain::Gain;
use super::generator::Generator;
use super::keep_1_in_n;
use super::plot_tap::{PLOT_SAMPLES, PlotTap};
use super::repeat;
use super::signal::{self, SampleRate, SignalFormat};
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
    Keep1InN { input: usize, factor: usize },
    Repeat { input: usize, factor: usize },
    Sum { a: usize, b: usize },
    Gain { input: usize, gain: Gain },
    LowPassFilter { input: usize, filter: LowPassFilter },
}

impl RuntimeOperation {
    fn requires_history(&self) -> bool {
        matches!(self, Self::LowPassFilter { .. })
    }

    fn seek_frame(&mut self, frame: usize) {
        match self {
            Self::Generator(generator) => generator.seek_frame(frame),
            Self::FileSource(source) => source.seek_frame(frame),
            Self::LowPassFilter { filter, .. } => filter.reset_state(),
            _ => {}
        }
    }
}

struct BufferLayout {
    offset: usize,
    frame_width: usize,
    capacity: usize,
    sample_rate: SampleRate,
}

impl BufferLayout {
    fn offset_at(&self, position: usize) -> usize {
        self.offset + (position % self.capacity) * self.frame_width
    }

    fn contiguous_frames(&self, position: usize) -> usize {
        self.capacity - position % self.capacity
    }
}

pub struct RuntimeGraph {
    nodes: Vec<RuntimeNode>,
    buffers: Vec<f32>,
    buffer_layouts: Vec<BufferLayout>,
    input_to_buffer: Vec<usize>,
    reader_positions: Vec<usize>,
    writer_positions: Vec<usize>,
    buffer_start_positions: Vec<usize>,
    reader_targets: Vec<usize>,
    writer_targets: Vec<usize>,
    file_taps: Vec<(usize, FileTap)>,
    plot_taps: Vec<(usize, PlotTap)>,
    sink_input: Option<usize>,
    remaining_frames: Option<usize>,
}

impl RuntimeGraph {
    pub fn new(
        nodes: Vec<RuntimeNode>,
        buffer_formats: &[SignalFormat],
        mut input_to_buffer: Vec<usize>,
        output_buffer: Option<usize>,
    ) -> Self {
        let sink_input = output_buffer.map(|buffer| {
            let index = input_to_buffer.len();
            input_to_buffer.push(buffer);
            index
        });

        let reader_positions = vec![0; input_to_buffer.len()];
        let writer_positions = vec![0; buffer_formats.len()];
        let buffer_start_positions = vec![0; buffer_formats.len()];

        let reader_targets = vec![0; input_to_buffer.len()];
        let writer_targets = vec![0; buffer_formats.len()];

        let mut buffer_layouts = Vec::with_capacity(buffer_formats.len());
        let mut offset = 0;

        for &format in buffer_formats {
            let layout = BufferLayout {
                offset,
                frame_width: format.frame_width(),
                capacity: BLOCK_FRAMES,
                sample_rate: format.sample_rate,
            };

            offset += layout.capacity * layout.frame_width;
            buffer_layouts.push(layout);
        }

        let buffers = vec![0.0; offset];
        let file_taps = vec![];
        let plot_taps = vec![];

        let remaining_frames = if let Some(input) = sink_input {
            let sink_rate = buffer_layouts[input_to_buffer[input]].sample_rate;

            nodes.iter().try_fold(0, |max_frames, node| {
                let count = match &node.operation {
                    RuntimeOperation::Generator(generator) => generator.realtime_frame_count(),
                    RuntimeOperation::FileSource(source) => source.realtime_frame_count(),
                    _ => return Some(max_frames),
                }?;

                let source_rate = buffer_layouts[node.first_output].sample_rate;
                let count = signal::convert_frames_ceil(count, source_rate, sink_rate);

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
            reader_positions,
            writer_positions,
            buffer_start_positions,
            reader_targets,
            writer_targets,
            file_taps,
            plot_taps,
            sink_input,
            remaining_frames,
        }
    }

    pub fn process(&mut self, mut output: &mut [f32]) {
        let input = self.sink_input.unwrap();
        let buffer = self.input_to_buffer[input];

        while !output.is_empty() {
            let layout = &self.buffer_layouts[buffer];
            let position = self.reader_positions[input];
            let offset = layout.offset_at(position);
            let frame_width = layout.frame_width;

            let block_frames = BLOCK_FRAMES.min(layout.contiguous_frames(position));
            let chunk_size = output.len().min(block_frames * frame_width);

            let (chunk, tail) = output.split_at_mut(chunk_size);

            let frames = self.process_frames(chunk.len() / frame_width, false);
            let len = frames * frame_width;

            let (signal, padding) = chunk.split_at_mut(len);

            signal.copy_from_slice(&self.buffers[offset..offset + len]);
            padding.fill(0.0);

            self.reader_positions[input] += frames;

            output = tail;
        }
    }

    pub fn process_next_block(&mut self) {
        let frames = self.process_frames(BLOCK_FRAMES, true);

        self.reader_positions[self.sink_input.unwrap()] += frames;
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
            self.request_realtime_frames(count);
            self.run_scheduler(blocking);
        }

        count
    }

    pub fn process_window(&mut self, frame: usize, rate: SampleRate) {
        let requires_history = self
            .nodes
            .iter()
            .any(|node| node.operation.requires_history());

        let seek = if requires_history { 0 } else { frame };

        self.seek_frame(seek, rate);

        let analytical_rate = self.analytical_sample_rate();

        let start = Ratio::from_integer((frame - seek) as u64) / rate.as_ratio();
        let duration = Ratio::from_integer(PLOT_SAMPLES as u64) / analytical_rate.as_ratio();
        let end = start + duration;

        for index in 0..self.plot_taps.len() {
            let input = self.plot_taps[index].0;
            let buffer = self.input_to_buffer[input];
            let tap_rate = self.buffer_layouts[buffer].sample_rate;

            let skip = signal::convert_frames_floor(frame, rate, tap_rate)
                - self.buffer_start_positions[buffer];

            let frames = usize::try_from((end * tap_rate.as_ratio()).ceil().to_integer()).unwrap();

            self.plot_taps[index].1.capture_window(skip);

            self.request_frames(input, frames);
        }

        self.run_scheduler(false);
    }

    fn run_scheduler(&mut self, blocking: bool) {
        self.propagate_demand();

        loop {
            let mut progressed = false;

            for index in 0..self.nodes.len() {
                let demand = self.node_output_demand(index);
                let (input_frames, output_frames) = self.plan_node(index, demand);

                if input_frames != 0 || output_frames != 0 {
                    self.process_node(index, input_frames, output_frames);
                    progressed = true;
                }
            }

            for index in 0..self.file_taps.len() {
                let input = self.file_taps[index].0;

                while let Some((frames, range)) = self.plan_tap(input) {
                    let tap = &mut self.file_taps[index].1;

                    if blocking {
                        tap.wait_for_space(range.len());
                    }

                    tap.process(&self.buffers[range]);
                    self.reader_positions[input] += frames;
                    progressed = true;
                }
            }

            for index in 0..self.plot_taps.len() {
                let input = self.plot_taps[index].0;

                while let Some((frames, range)) = self.plan_tap(input) {
                    self.plot_taps[index].1.process(&self.buffers[range]);
                    self.reader_positions[input] += frames;
                    progressed = true;
                }
            }

            if self
                .writer_positions
                .iter()
                .zip(&self.writer_targets)
                .all(|(position, target)| position >= target)
            {
                break;
            }

            debug_assert!(progressed);
        }
    }

    fn process_node(&mut self, index: usize, input_frames: usize, output_frames: usize) {
        let node = &mut self.nodes[index];

        let layout = &self.buffer_layouts[node.first_output];
        let offset = layout.offset;
        let start = layout.offset_at(self.writer_positions[node.first_output]) - offset;
        let input_len = input_frames * layout.frame_width;
        let output_len = output_frames * layout.frame_width;

        let (previous, current) = self.buffers.split_at_mut(offset);
        let target = &mut current[start..start + output_len];

        match &mut node.operation {
            RuntimeOperation::Generator(generator) => {
                if self.sink_input.is_some() {
                    generator.process(target);
                } else {
                    generator.process_analytical(target);
                }
            }
            RuntimeOperation::FileSource(source) => {
                if self.sink_input.is_some() {
                    source.process(target);
                } else {
                    source.process_finite(target);
                }
            }
            RuntimeOperation::RealToComplex { i, q } => {
                let i_offset = self.buffer_layouts[self.input_to_buffer[*i]]
                    .offset_at(self.reader_positions[*i]);
                let q_offset = self.buffer_layouts[self.input_to_buffer[*q]]
                    .offset_at(self.reader_positions[*q]);

                conversion::real_to_complex(
                    &previous[i_offset..i_offset + input_frames],
                    &previous[q_offset..q_offset + input_frames],
                    target,
                );

                self.reader_positions[*i] += input_frames;
                self.reader_positions[*q] += input_frames;
            }
            RuntimeOperation::ComplexToReal { input } => {
                let input_offset = self.buffer_layouts[self.input_to_buffer[*input]]
                    .offset_at(self.reader_positions[*input]);
                let q_layout = &self.buffer_layouts[node.first_output + 1];
                let q_offset = q_layout.offset;
                let q_start =
                    q_layout.offset_at(self.writer_positions[node.first_output + 1]) - q_offset;

                let (i, q) = current.split_at_mut(q_offset - offset);

                conversion::complex_to_real(
                    &previous[input_offset..input_offset + input_frames * 2],
                    &mut i[start..start + output_len],
                    &mut q[q_start..q_start + output_len],
                );

                self.reader_positions[*input] += input_frames;
                self.writer_positions[node.first_output + 1] += output_frames;
            }
            RuntimeOperation::Keep1InN { input, factor } => {
                let buffer = self.input_to_buffer[*input];
                let position = self.buffer_start_positions[buffer] + self.reader_positions[*input];
                let phase = position % *factor;

                let offset = self.buffer_layouts[buffer].offset_at(self.reader_positions[*input]);

                keep_1_in_n::process(
                    &previous[offset..offset + input_len],
                    target,
                    layout.frame_width,
                    *factor,
                    phase,
                );

                self.reader_positions[*input] += input_frames;
            }
            RuntimeOperation::Repeat { input, factor } => {
                let buffer = node.first_output;
                let position = self.buffer_start_positions[buffer] + self.writer_positions[buffer];
                let phase = position % *factor;

                let offset = self.buffer_layouts[self.input_to_buffer[*input]]
                    .offset_at(self.reader_positions[*input]);

                let len = repeat::required_input_frames(output_frames, *factor, phase)
                    * layout.frame_width;

                repeat::process(
                    &previous[offset..offset + len],
                    target,
                    layout.frame_width,
                    *factor,
                    phase,
                );

                self.reader_positions[*input] += input_frames;
            }
            RuntimeOperation::Sum { a, b } => {
                let a_offset = self.buffer_layouts[self.input_to_buffer[*a]]
                    .offset_at(self.reader_positions[*a]);
                let b_offset = self.buffer_layouts[self.input_to_buffer[*b]]
                    .offset_at(self.reader_positions[*b]);

                sum::process(
                    &previous[a_offset..a_offset + input_len],
                    &previous[b_offset..b_offset + input_len],
                    target,
                );

                self.reader_positions[*a] += input_frames;
                self.reader_positions[*b] += input_frames;
            }
            RuntimeOperation::Gain { input, gain } => {
                let offset = self.buffer_layouts[self.input_to_buffer[*input]]
                    .offset_at(self.reader_positions[*input]);

                gain.process(&previous[offset..offset + input_len], target);

                self.reader_positions[*input] += input_frames;
            }
            RuntimeOperation::LowPassFilter { input, filter } => {
                let offset = self.buffer_layouts[self.input_to_buffer[*input]]
                    .offset_at(self.reader_positions[*input]);

                filter.process(&previous[offset..offset + input_len], target);

                self.reader_positions[*input] += input_frames;
            }
        }

        self.writer_positions[node.first_output] += output_frames;
    }

    fn plan_node(&self, index: usize, output_limit: usize) -> (usize, usize) {
        let node = &self.nodes[index];

        let output_frames = output_limit.min(self.contiguous_writable_frames(node.first_output));

        let frames = match &node.operation {
            RuntimeOperation::Generator(_) | RuntimeOperation::FileSource(_) => {
                return (0, output_frames);
            }
            RuntimeOperation::RealToComplex { i, q } => output_frames
                .min(self.contiguous_readable_frames(*i))
                .min(self.contiguous_readable_frames(*q)),
            RuntimeOperation::ComplexToReal { input } => output_frames
                .min(self.contiguous_readable_frames(*input))
                .min(self.contiguous_writable_frames(node.first_output + 1)),
            RuntimeOperation::Keep1InN { input, factor } => {
                let buffer = self.input_to_buffer[*input];
                let position = self.buffer_start_positions[buffer] + self.reader_positions[*input];
                let phase = position % *factor;

                return keep_1_in_n::plan(
                    self.contiguous_readable_frames(*input),
                    output_frames,
                    *factor,
                    phase,
                );
            }
            RuntimeOperation::Repeat { input, factor } => {
                let buffer = node.first_output;
                let position = self.buffer_start_positions[buffer] + self.writer_positions[buffer];
                let phase = position % *factor;

                return repeat::plan(
                    self.contiguous_readable_frames(*input),
                    output_frames,
                    *factor,
                    phase,
                );
            }
            RuntimeOperation::Sum { a, b } => output_frames
                .min(self.contiguous_readable_frames(*a))
                .min(self.contiguous_readable_frames(*b)),
            RuntimeOperation::Gain { input, .. }
            | RuntimeOperation::LowPassFilter { input, .. } => {
                output_frames.min(self.contiguous_readable_frames(*input))
            }
        };

        (frames, frames)
    }

    fn plan_tap(&self, input: usize) -> Option<(usize, Range<usize>)> {
        let frames = self
            .frames_to_consume(input)
            .min(self.contiguous_readable_frames(input));

        if frames == 0 {
            return None;
        }

        let layout = &self.buffer_layouts[self.input_to_buffer[input]];
        let offset = layout.offset_at(self.reader_positions[input]);
        let len = frames * layout.frame_width;

        Some((frames, offset..offset + len))
    }

    pub fn seek_frame(&mut self, frame: usize, rate: SampleRate) {
        self.reader_positions.fill(0);
        self.writer_positions.fill(0);
        self.reader_targets.fill(0);
        self.writer_targets.fill(0);

        for (position, layout) in self
            .buffer_start_positions
            .iter_mut()
            .zip(&self.buffer_layouts)
        {
            *position = signal::convert_frames_floor(frame, rate, layout.sample_rate);
        }

        for node in &mut self.nodes {
            let position = self.buffer_start_positions[node.first_output];

            node.operation.seek_frame(position);
        }
    }

    pub fn add_file_tap(&mut self, buffer: usize, tap: FileTap) {
        let input = self.add_input(buffer);
        self.file_taps.push((input, tap));
    }

    pub fn add_plot_tap(&mut self, buffer: usize, tap: PlotTap) {
        let input = self.add_input(buffer);
        self.plot_taps.push((input, tap));
    }

    pub fn analytical_sample_rate(&self) -> SampleRate {
        self.plot_taps
            .iter()
            .map(|(input, _)| self.buffer_layouts[self.input_to_buffer[*input]].sample_rate)
            .min()
            .unwrap()
    }

    pub fn max_window_start(&self, rate: SampleRate) -> usize {
        self.nodes
            .iter()
            .filter_map(|node| {
                let count = match &node.operation {
                    RuntimeOperation::Generator(generator) => generator.frame_count(),
                    RuntimeOperation::FileSource(source) => source.frame_count(),
                    _ => return None,
                };

                let source_rate = self.buffer_layouts[node.first_output].sample_rate;

                Some(signal::convert_frames_ceil(count, source_rate, rate))
            })
            .max()
            .unwrap()
            .saturating_sub(1)
    }

    pub fn is_finished(&self) -> bool {
        self.remaining_frames == Some(0)
    }

    pub fn has_output(&self) -> bool {
        self.sink_input.is_some()
    }

    fn propagate_demand(&mut self) {
        for index in (0..self.nodes.len()).rev() {
            let frames = self.node_output_demand(index);

            if frames == 0 {
                continue;
            }

            match self.nodes[index].operation {
                RuntimeOperation::Generator(_) | RuntimeOperation::FileSource(_) => {}
                RuntimeOperation::RealToComplex { i, q } => {
                    self.request_frames(i, frames);
                    self.request_frames(q, frames);
                }
                RuntimeOperation::ComplexToReal { input } => {
                    self.request_frames(input, frames);
                }
                RuntimeOperation::Keep1InN { input, factor } => {
                    let buffer = self.input_to_buffer[input];
                    let position =
                        self.buffer_start_positions[buffer] + self.reader_positions[input];
                    let phase = position % factor;

                    self.request_frames(
                        input,
                        keep_1_in_n::required_input_frames(frames, factor, phase),
                    );
                }
                RuntimeOperation::Repeat { input, factor } => {
                    let buffer = self.nodes[index].first_output;
                    let position =
                        self.buffer_start_positions[buffer] + self.writer_positions[buffer];
                    let phase = position % factor;

                    self.request_frames(
                        input,
                        repeat::required_input_frames(frames, factor, phase),
                    );
                }
                RuntimeOperation::Sum { a, b } => {
                    self.request_frames(a, frames);
                    self.request_frames(b, frames);
                }
                RuntimeOperation::Gain { input, .. }
                | RuntimeOperation::LowPassFilter { input, .. } => {
                    self.request_frames(input, frames);
                }
            }
        }
    }

    fn node_output_demand(&self, index: usize) -> usize {
        let node = &self.nodes[index];
        let frames = self.frames_to_produce(node.first_output);

        match node.operation {
            RuntimeOperation::ComplexToReal { .. } => {
                frames.max(self.frames_to_produce(node.first_output + 1))
            }
            _ => frames,
        }
    }

    fn readable_frames(&self, input: usize) -> usize {
        let buffer = self.input_to_buffer[input];

        self.writer_positions[buffer] - self.reader_positions[input]
    }

    fn writable_frames(&self, buffer: usize) -> usize {
        let writer_position = self.writer_positions[buffer];

        let min_reader_position = self
            .input_to_buffer
            .iter()
            .zip(&self.reader_positions)
            .filter(|&(&index, _)| index == buffer)
            .map(|(_, &position)| position)
            .min()
            .unwrap_or(writer_position);

        self.buffer_layouts[buffer].capacity - (writer_position - min_reader_position)
    }

    fn contiguous_readable_frames(&self, input: usize) -> usize {
        let buffer = self.input_to_buffer[input];
        let position = self.reader_positions[input];

        self.readable_frames(input)
            .min(self.buffer_layouts[buffer].contiguous_frames(position))
    }

    fn contiguous_writable_frames(&self, buffer: usize) -> usize {
        let position = self.writer_positions[buffer];

        self.writable_frames(buffer)
            .min(self.buffer_layouts[buffer].contiguous_frames(position))
    }

    fn add_input(&mut self, buffer: usize) -> usize {
        let index = self.input_to_buffer.len();

        self.input_to_buffer.push(buffer);
        self.reader_positions.push(0);
        self.reader_targets.push(0);

        index
    }

    fn request_frames(&mut self, input: usize, frames: usize) {
        let buffer = self.input_to_buffer[input];
        let target = self.reader_positions[input] + frames;

        self.reader_targets[input] = target;
        self.writer_targets[buffer] = self.writer_targets[buffer].max(target);
    }

    fn request_realtime_frames(&mut self, frames: usize) {
        let input = self.sink_input.unwrap();
        let rate = self.buffer_layouts[self.input_to_buffer[input]].sample_rate;
        let target = self.reader_positions[input] + frames;

        self.request_frames(input, frames);

        for index in 0..self.file_taps.len() {
            self.request_frames_until(self.file_taps[index].0, target, rate);
        }

        for index in 0..self.plot_taps.len() {
            self.request_frames_until(self.plot_taps[index].0, target, rate);
        }
    }

    fn request_frames_until(&mut self, input: usize, position: usize, rate: SampleRate) {
        let target_rate = self.buffer_layouts[self.input_to_buffer[input]].sample_rate;
        let target = signal::convert_frames_ceil(position, rate, target_rate);

        self.request_frames(input, target - self.reader_positions[input]);
    }

    fn frames_to_consume(&self, input: usize) -> usize {
        self.reader_targets[input].saturating_sub(self.reader_positions[input])
    }

    fn frames_to_produce(&self, buffer: usize) -> usize {
        self.writer_targets[buffer].saturating_sub(self.writer_positions[buffer])
    }
}
