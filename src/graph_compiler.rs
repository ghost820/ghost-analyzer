use std::collections::{HashMap, HashSet};

use egui_snarl::{InPinId, NodeId, OutPinId, Snarl};
use hound::WavReader;

use crate::Node;
use crate::dsp::{
    self, FileSink, FileTap, PlotReader, PlotTap, RuntimeGraph, RuntimeNode, RuntimeOperation,
    SignalFormat, SignalType,
};

pub struct CompiledGraph {
    pub runtime: RuntimeGraph,
    pub sample_rate: u32,
    pub channels: u16,
    pub file_writers: Vec<FileSink>,
    pub plot_readers: Vec<(NodeId, PlotReader, SignalType)>,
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

    let (sample_rate, channels) = order
        .iter()
        .find_map(|&node| match &graph[node] {
            Node::FileSource { path, .. } if path.ends_with(".wav") => {
                let spec = WavReader::open(path).unwrap().spec();
                Some((spec.sample_rate, spec.channels))
            }
            _ => None,
        })
        .unwrap_or((48000, 1));

    let mut nodes = Vec::with_capacity(order.len());
    let mut indices = HashMap::new();
    let mut buffer_formats = Vec::new();

    for node in order {
        let operation = compile_node(graph, node, &indices, sample_rate, channels);

        let format = match &operation {
            RuntimeOperation::Generator(generator) => generator.format,
            RuntimeOperation::FileSource(source) => source.format,
            RuntimeOperation::RealToComplex { .. } => SignalFormat {
                signal_type: SignalType::Complex,
                channels: 1,
            },
            RuntimeOperation::ComplexToReal { .. } => SignalFormat {
                signal_type: SignalType::Real,
                channels: 1,
            },
            RuntimeOperation::Gain { input, .. } => buffer_formats[*input],
            RuntimeOperation::Sum { a, .. } => buffer_formats[*a],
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

    let mut runtime = RuntimeGraph::new(nodes, &buffer_formats, output_idx);

    let mut file_writers = Vec::new();

    for (input, path) in file_inputs {
        let index = indices[&input];
        let format = buffer_formats[index];
        let capacity = sample_rate as usize * format.frame_width();

        let (tap, consumer) = FileTap::new(capacity);
        let writer = FileSink::new(path, sample_rate, format, consumer);

        runtime.add_file_tap(index, tap);
        file_writers.push(writer);
    }

    let mut plot_readers = Vec::new();

    for (id, input) in plot_inputs {
        let index = indices[&input];
        let format = buffer_formats[index];

        let (tap, reader) = PlotTap::new(format);

        runtime.add_plot_tap(index, tap);
        plot_readers.push((id, reader, format.signal_type));
    }

    let channels = output_idx
        .map(|index| buffer_formats[index].channels)
        .unwrap_or(channels);

    CompiledGraph {
        runtime,
        sample_rate,
        channels,
        file_writers,
        plot_readers,
        sink: sink.map(|(_, sink)| sink),
    }
}

fn compile_node(
    graph: &Snarl<Node>,
    node: NodeId,
    indices: &HashMap<OutPinId, usize>,
    sample_rate: u32,
    channels: u16,
) -> RuntimeOperation {
    match &graph[node] {
        Node::Generator {
            signal_type,
            params,
            loop_enabled,
        } => RuntimeOperation::Generator(dsp::Generator::new(
            sample_rate,
            SignalFormat {
                signal_type: *signal_type,
                channels: match signal_type {
                    SignalType::Real => channels,
                    SignalType::Complex => 1,
                },
            },
            params.clone(),
            *loop_enabled,
        )),
        Node::FileSource { path, loop_enabled } => {
            RuntimeOperation::FileSource(dsp::FileSource::new(path, sample_rate, *loop_enabled))
        }
        Node::RealToComplex => RuntimeOperation::RealToComplex {
            i: indices[&input_source(graph, node, 0)],
            q: indices[&input_source(graph, node, 1)],
        },
        Node::ComplexToReal => RuntimeOperation::ComplexToReal {
            input: indices[&input_source(graph, node, 0)],
        },
        Node::Sum => RuntimeOperation::Sum {
            a: indices[&input_source(graph, node, 0)],
            b: indices[&input_source(graph, node, 1)],
        },
        Node::Gain(dsp) => RuntimeOperation::Gain {
            input: indices[&input_source(graph, node, 0)],
            gain: dsp.clone(),
        },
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
