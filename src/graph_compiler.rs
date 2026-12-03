use std::collections::{HashMap, HashSet};

use egui_snarl::{InPinId, NodeId, Snarl};
use hound::WavReader;

use crate::Node;
use crate::dsp::FileSink;
use crate::dsp::{self, FileTap, PlotReader, PlotTap, RuntimeGraph, RuntimeNode};

pub struct CompiledGraph {
    pub runtime: RuntimeGraph,
    pub sample_rate: u32,
    pub channels: u16,
    pub file_writers: Vec<FileSink>,
    pub plot_readers: Vec<(NodeId, PlotReader)>,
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

    let output = sink.as_ref().map(|(id, _)| input_node(graph, *id, 0));

    if let Some(node) = output {
        visit_node(graph, node, &mut visited, &mut order);
    }

    let mut file_inputs = Vec::new();

    if output.is_some() {
        for (id, node) in graph.node_ids() {
            if let Node::FileSink { path } = node {
                let input = input_node(graph, id, 0);

                visit_node(graph, input, &mut visited, &mut order);
                file_inputs.push((input, path));
            }
        }
    }

    let mut plot_inputs = Vec::new();

    for (id, node) in graph.node_ids() {
        if matches!(node, Node::TimePlot(_) | Node::FftPlot(_)) {
            let input = input_node(graph, id, 0);

            visit_node(graph, input, &mut visited, &mut order);
            plot_inputs.push((id, input));
        }
    }

    let (sample_rate, channels) = order
        .iter()
        .find_map(|&node| match &graph[node] {
            Node::FileSource { path, .. } => {
                let spec = WavReader::open(path).unwrap().spec();
                Some((spec.sample_rate, spec.channels))
            }
            _ => None,
        })
        .unwrap_or((48000, 1));

    let mut nodes = Vec::with_capacity(order.len());
    let mut indices = HashMap::new();

    for node in order {
        let runtime_node = compile_node(graph, node, &indices, sample_rate, channels);

        indices.insert(node, nodes.len());
        nodes.push(runtime_node);
    }

    let output_idx = output.map(|id| indices[&id]);

    let mut runtime = RuntimeGraph::new(nodes, output_idx, channels);

    let mut file_writers = Vec::new();
    let capacity = sample_rate as usize * usize::from(channels);

    for (input, path) in file_inputs {
        let (tap, consumer) = FileTap::new(capacity);
        let writer = FileSink::new(path, sample_rate, channels, consumer);

        runtime.add_file_tap(indices[&input], tap);
        file_writers.push(writer);
    }

    let mut plot_readers = Vec::new();

    for (id, input) in plot_inputs {
        let (tap, reader) = PlotTap::new(channels);

        runtime.add_plot_tap(indices[&input], tap);
        plot_readers.push((id, reader));
    }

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
    indices: &HashMap<NodeId, usize>,
    sample_rate: u32,
    channels: u16,
) -> RuntimeNode {
    match &graph[node] {
        Node::Generator {
            params,
            loop_enabled,
        } => RuntimeNode::Generator(dsp::Generator::new(
            sample_rate,
            channels,
            params.clone(),
            *loop_enabled,
        )),
        Node::FileSource { path, loop_enabled } => {
            RuntimeNode::FileSource(dsp::FileSource::new(path, *loop_enabled))
        }
        Node::Sum => RuntimeNode::Sum {
            a: indices[&input_node(graph, node, 0)],
            b: indices[&input_node(graph, node, 1)],
        },
        Node::Gain(dsp) => RuntimeNode::Gain {
            input: indices[&input_node(graph, node, 0)],
            gain: dsp.clone(),
        },
        Node::FileSink { .. }
        | Node::NullSink
        | Node::AudioSink
        | Node::TimePlot(_)
        | Node::FftPlot(_) => {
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

fn input_node(graph: &Snarl<Node>, node: NodeId, input: usize) -> NodeId {
    graph.in_pin(InPinId { node, input }).remotes[0].node
}
