use std::collections::{HashMap, HashSet};

use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use hound::WavReader;

use crate::Node;
use crate::dsp::{
    self, FileSink, FileTap, PlotReader, PlotTap, RuntimeGraph, RuntimeNode, RuntimeOperation,
    SampleRate, SignalFormat, SignalType,
};

pub struct CompiledGraph {
    pub runtime: RuntimeGraph,
    pub output_format: Option<SignalFormat>,
    pub file_writers: Vec<FileSink>,
    pub plot_readers: Vec<(NodeId, PlotReader, SignalFormat)>,
    pub sink: Option<OutputSink>,
}

pub enum OutputSink {
    Null,
    Audio,
}

pub fn compile(graph: &Snarl<Node>) -> CompiledGraph {
    let sink = graph.node_ids().find_map(|(id, node)| match node {
        Node::NullSink => Some((id, OutputSink::Null)),
        Node::AudioSink => Some((id, OutputSink::Audio)),
        _ => None,
    });

    let mut visited = HashSet::new();
    let mut order = Vec::new();

    let output = sink.as_ref().map(|(id, _)| input_source(graph, *id, 0));

    if let Some(output) = output {
        visit_node(graph, output.node, &mut visited, &mut order);
    }

    let mut file_inputs = Vec::new();

    if output.is_some() {
        for (id, node) in graph.node_ids() {
            if let Node::FileSink { path } = node {
                let input = input_source(graph, id, 0);

                visit_node(graph, input.node, &mut visited, &mut order);
                file_inputs.push((input, path));
            }
        }
    }

    let mut plot_inputs = Vec::new();

    for (id, node) in graph.node_ids() {
        if matches!(node, Node::TimePlot(_) | Node::FftPlot(_) | Node::IqPlot(_)) {
            let input = input_source(graph, id, 0);

            visit_node(graph, input.node, &mut visited, &mut order);
            plot_inputs.push((id, input));
        }
    }

    let channels = order
        .iter()
        .find_map(|&node| match &graph[node] {
            Node::FileSource { path, .. } if path.ends_with(".wav") => {
                Some(WavReader::open(path).unwrap().spec().channels)
            }
            _ => None,
        })
        .unwrap_or(1);

    let mut nodes = Vec::with_capacity(order.len());
    let mut indices = HashMap::new();
    let mut buffer_formats: Vec<SignalFormat> = Vec::new();
    let mut input_to_buffer = Vec::new();

    for node in order {
        let operation = compile_node(
            graph,
            node,
            &indices,
            &mut input_to_buffer,
            &buffer_formats,
            channels,
        );

        let input_format = |input: usize| buffer_formats[input_to_buffer[input]];

        let format = match &operation {
            RuntimeOperation::Generator(generator) => generator.format,
            RuntimeOperation::FileSource(source) => source.format,
            RuntimeOperation::RealToComplex { i, .. } => SignalFormat {
                sample_rate: input_format(*i).sample_rate,
                signal_type: SignalType::Complex,
                channels: 1,
            },
            RuntimeOperation::ComplexToReal { input } => SignalFormat {
                sample_rate: input_format(*input).sample_rate,
                signal_type: SignalType::Real,
                channels: 1,
            },
            RuntimeOperation::Keep1InN { input, factor } => {
                let format = input_format(*input);

                SignalFormat {
                    sample_rate: format.sample_rate / *factor,
                    ..format
                }
            }
            RuntimeOperation::Repeat { input, factor } => {
                let format = input_format(*input);

                SignalFormat {
                    sample_rate: format.sample_rate * *factor,
                    ..format
                }
            }
            RuntimeOperation::Gain { input, .. }
            | RuntimeOperation::LowPassFilter { input, .. } => input_format(*input),
            RuntimeOperation::Sum { a, .. } => input_format(*a),
        };

        let first_output = buffer_formats.len();

        let output_count = match &operation {
            RuntimeOperation::ComplexToReal { .. } => 2,
            _ => 1,
        };

        for output in 0..output_count {
            indices.insert(OutPinId { node, output }, buffer_formats.len());
            buffer_formats.push(format);
        }

        nodes.push(RuntimeNode {
            first_output,
            operation,
        });
    }

    let output_idx = output.map(|id| indices[&id]);

    let mut runtime = RuntimeGraph::new(nodes, &buffer_formats, input_to_buffer, output_idx);

    let mut file_writers = Vec::new();

    for (input, path) in file_inputs {
        let index = indices[&input];
        let format = buffer_formats[index];
        let capacity = format.sample_rate.as_f64().ceil() as usize * format.frame_width();

        let (tap, consumer) = FileTap::new(capacity);
        let writer = FileSink::new(path, format, consumer);

        runtime.add_file_tap(index, tap);
        file_writers.push(writer);
    }

    let mut plot_readers = Vec::new();

    for (id, input) in plot_inputs {
        let index = indices[&input];
        let format = buffer_formats[index];

        let (tap, reader) = PlotTap::new(format);

        runtime.add_plot_tap(index, tap);
        plot_readers.push((id, reader, format));
    }

    CompiledGraph {
        runtime,
        output_format: output_idx.map(|index| buffer_formats[index]),
        file_writers,
        plot_readers,
        sink: sink.map(|(_, sink)| sink),
    }
}

fn compile_node(
    graph: &Snarl<Node>,
    node: NodeId,
    indices: &HashMap<OutPinId, usize>,
    input_to_buffer: &mut Vec<usize>,
    buffer_formats: &[SignalFormat],
    channels: u16,
) -> RuntimeOperation {
    let mut input = |port| {
        let buffer = indices[&input_source(graph, node, port)];
        let index = input_to_buffer.len();

        input_to_buffer.push(buffer);

        index
    };

    match &graph[node] {
        Node::Generator {
            sample_rate,
            signal_type,
            params,
            loop_enabled,
        } => RuntimeOperation::Generator(dsp::Generator::new(
            SignalFormat {
                sample_rate: SampleRate::from_hz((*sample_rate).into()),
                signal_type: *signal_type,
                channels: match signal_type {
                    SignalType::Real => channels,
                    SignalType::Complex => 1,
                },
            },
            params.clone(),
            *loop_enabled,
        )),
        Node::FileSource {
            path,
            sample_rate,
            loop_enabled,
        } => RuntimeOperation::FileSource(dsp::FileSource::new(
            path,
            SampleRate::from_hz((*sample_rate).into()),
            *loop_enabled,
        )),
        Node::RealToComplex => RuntimeOperation::RealToComplex {
            i: input(0),
            q: input(1),
        },
        Node::ComplexToReal => RuntimeOperation::ComplexToReal { input: input(0) },
        Node::Keep1InN { factor } => RuntimeOperation::Keep1InN {
            input: input(0),
            factor: *factor,
        },
        Node::Repeat { factor } => RuntimeOperation::Repeat {
            input: input(0),
            factor: *factor,
        },
        Node::Sum => RuntimeOperation::Sum {
            a: input(0),
            b: input(1),
        },
        Node::Gain(dsp) => RuntimeOperation::Gain {
            input: input(0),
            gain: dsp.clone(),
        },
        Node::LowPassFilter(params) => {
            let index = input(0);
            let format = buffer_formats[input_to_buffer[index]];

            RuntimeOperation::LowPassFilter {
                input: index,
                filter: dsp::LowPassFilter::new(format, params.clone()),
            }
        }
        Node::FileSink { .. }
        | Node::NullSink
        | Node::AudioSink
        | Node::TimePlot(_)
        | Node::FftPlot(_)
        | Node::IqPlot(_) => {
            unreachable!()
        }
    }
}

fn visit_node(
    graph: &Snarl<Node>,
    node: NodeId,
    visited: &mut HashSet<NodeId>,
    order: &mut Vec<NodeId>,
) {
    if !visited.insert(node) {
        return;
    }

    for (from, to) in graph.wires() {
        if to.node == node {
            visit_node(graph, from.node, visited, order);
        }
    }

    order.push(node);
}

fn input_source(graph: &Snarl<Node>, node: NodeId, input: usize) -> OutPinId {
    graph.in_pin(InPinId { node, input }).remotes[0]
}
