mod dsp;
mod graph_compiler;

use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    Button, CentralPanel, Checkbox, Color32, ComboBox, DragValue, Frame, Key, Pos2, Slider,
    TextEdit, Ui, Visuals, vec2,
};
use eframe::{App, NativeOptions};
use egui_plot::{Line, Plot, PlotPoints};
use egui_snarl::ui::{PinInfo, SnarlPin, SnarlStyle, SnarlViewer, SnarlWidget};
use egui_snarl::{InPin, NodeId, OutPin, Snarl};

use dsp::{FileSinkThread, GeneratorParams, PLOT_SAMPLES, PlotReader, RuntimeGraph, SignalType};
use graph_compiler::{CompiledGraph, OutputSink};

enum Node {
    Generator {
        signal_type: SignalType,
        params: Arc<GeneratorParams>,
        loop_enabled: bool,
    },
    FileSource {
        path: String,
        loop_enabled: bool,
    },
    Sum,
    Gain(dsp::Gain),
    FileSink {
        path: String,
    },
    NullSink,
    AudioSink,
    TimePlot(Option<PlotData>),
    FftPlot(Option<FftPlotData>),
}

struct PlotData {
    reader: PlotReader,
    sample_rate: u32,
}

struct FftPlotData {
    plot: PlotData,
    spectrum: dsp::Spectrum,
}

struct GraphViewer {
    analytical: bool,
    running: bool,
    params_changed: bool,
}

impl SnarlViewer<Node> for GraphViewer {
    fn title(&mut self, node: &Node) -> String {
        match node {
            Node::Generator { .. } => "Generator".into(),
            Node::FileSource { .. } => "File Source".into(),
            Node::Sum => "Sum".into(),
            Node::Gain(_) => "Gain".into(),
            Node::FileSink { .. } => "File Sink".into(),
            Node::NullSink => "Null Sink".into(),
            Node::AudioSink => "Audio Sink".into(),
            Node::TimePlot(_) => "Time Plot".into(),
            Node::FftPlot(_) => "FFT Plot".into(),
        }
    }

    fn inputs(&mut self, node: &Node) -> usize {
        match node {
            Node::Generator { .. } | Node::FileSource { .. } => 0,
            Node::Sum => 2,
            Node::Gain(_)
            | Node::FileSink { .. }
            | Node::NullSink
            | Node::AudioSink
            | Node::TimePlot(_)
            | Node::FftPlot(_) => 1,
        }
    }

    fn outputs(&mut self, node: &Node) -> usize {
        match node {
            Node::Generator { .. } | Node::FileSource { .. } | Node::Gain(_) => 1,
            Node::Sum => 1,
            Node::FileSink { .. }
            | Node::NullSink
            | Node::AudioSink
            | Node::TimePlot(_)
            | Node::FftPlot(_) => 0,
        }
    }

    fn show_input(
        &mut self,
        _pin: &InPin,
        ui: &mut Ui,
        _snarl: &mut Snarl<Node>,
    ) -> impl SnarlPin + 'static {
        ui.label("In");
        PinInfo::default()
    }

    fn show_output(
        &mut self,
        _pin: &OutPin,
        ui: &mut Ui,
        _snarl: &mut Snarl<Node>,
    ) -> impl SnarlPin + 'static {
        ui.label("Out");
        PinInfo::default()
    }

    fn has_body(&mut self, node: &Node) -> bool {
        !matches!(node, Node::Sum | Node::NullSink | Node::AudioSink)
    }

    fn show_body(
        &mut self,
        node: NodeId,
        _inputs: &[InPin],
        _outputs: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) {
        match &mut snarl[node] {
            Node::Generator {
                signal_type,
                params,
                loop_enabled,
            } => {
                ui.vertical(|ui| {
                    ui.add_enabled_ui(!self.running, |ui| {
                        ComboBox::from_id_salt(("signal_type", node))
                            .selected_text(match signal_type {
                                SignalType::Real => "Real",
                                SignalType::Complex => "Complex",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(signal_type, SignalType::Real, "Real");
                                ui.selectable_value(signal_type, SignalType::Complex, "Complex");
                            });
                    });

                    let mut amplitude = params.amplitude();
                    let mut frequency = params.frequency();
                    let mut phase = params.phase();

                    if ui
                        .add(
                            DragValue::new(&mut amplitude)
                                .speed(0.01)
                                .prefix("Amplitude: "),
                        )
                        .changed()
                    {
                        params.set_amplitude(amplitude);
                        self.params_changed = true;
                    }

                    if ui
                        .add(
                            DragValue::new(&mut frequency)
                                .speed(1.0)
                                .prefix("Frequency: ")
                                .suffix(" Hz"),
                        )
                        .changed()
                    {
                        params.set_frequency(frequency);
                        self.params_changed = true;
                    }

                    if ui
                        .add(
                            DragValue::new(&mut phase)
                                .speed(0.01)
                                .prefix("Phase: ")
                                .suffix(" rad"),
                        )
                        .changed()
                    {
                        params.set_phase(phase);
                        self.params_changed = true;
                    }

                    if !self.analytical {
                        ui.add_enabled(!self.running, Checkbox::new(loop_enabled, "Loop"));
                    }

                    let mut samples = params.number_of_samples();

                    let enabled = self.analytical || (!self.running && !*loop_enabled);

                    if ui
                        .add_enabled(
                            enabled,
                            DragValue::new(&mut samples)
                                .speed(1.0)
                                .prefix("Number of samples: "),
                        )
                        .changed()
                    {
                        params.set_number_of_samples(samples);
                        self.params_changed = true;
                    }
                });
            }
            Node::FileSource { path, loop_enabled } => {
                ui.label("Path:");
                ui.add(TextEdit::singleline(path).min_size(vec2(300.0, 0.0)));

                if !self.analytical {
                    ui.add_enabled(!self.running, Checkbox::new(loop_enabled, "Loop"));
                }
            }
            Node::Sum => {}
            Node::Gain(dsp) => {
                let mut value = dsp.gain();

                if ui
                    .add(DragValue::new(&mut value).speed(0.01).prefix("Gain: "))
                    .changed()
                {
                    dsp.set_gain(value);
                    self.params_changed = true;
                }
            }
            Node::FileSink { path } => {
                ui.label("Path:");
                ui.add(TextEdit::singleline(path).min_size(vec2(300.0, 0.0)));
            }
            Node::NullSink | Node::AudioSink => {}
            Node::TimePlot(data) => {
                let sample_rate = data
                    .as_ref()
                    .map_or(48000.0, |data| f64::from(data.sample_rate));

                let points = match data {
                    Some(data) => {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));

                        data.reader
                            .read()
                            .iter()
                            .enumerate()
                            .map(|(i, &sample)| [i as f64 / sample_rate, f64::from(sample)])
                            .collect()
                    }
                    None => PlotPoints::default(),
                };

                Plot::new(("time_plot", node))
                    .width(300.0)
                    .height(150.0)
                    .x_axis_label("Time [s]")
                    .show(ui, |plot_ui| {
                        plot_ui.set_plot_bounds_x(0.0..=PLOT_SAMPLES as f64 / sample_rate);
                        plot_ui.set_plot_bounds_y(-1.0..=1.0);
                        plot_ui.line(Line::new("Signal", points));
                    });
            }
            Node::FftPlot(data) => {
                let sample_rate = data
                    .as_ref()
                    .map_or(48000.0, |data| f64::from(data.plot.sample_rate));

                let frequency_step = sample_rate / PLOT_SAMPLES as f64;

                let points = match data {
                    Some(data) => {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));

                        data.spectrum
                            .process(data.plot.reader.read())
                            .enumerate()
                            .map(|(i, amplitude)| [i as f64 * frequency_step, f64::from(amplitude)])
                            .collect()
                    }
                    None => PlotPoints::default(),
                };

                Plot::new(("fft_plot", node))
                    .width(300.0)
                    .height(150.0)
                    .x_axis_label("Frequency [Hz]")
                    .show(ui, |plot_ui| {
                        plot_ui.set_plot_bounds_x(0.0..=sample_rate / 2.0);
                        plot_ui.set_plot_bounds_y(0.0..=1.0);
                        plot_ui.line(Line::new("Spectrum", points));
                    });
            }
        }
    }

    fn has_graph_menu(&mut self, _pos: Pos2, _snarl: &mut Snarl<Node>) -> bool {
        true
    }

    fn show_graph_menu(&mut self, pos: Pos2, ui: &mut Ui, snarl: &mut Snarl<Node>) {
        if ui.button("Generator").clicked() {
            snarl.insert_node(
                pos,
                Node::Generator {
                    signal_type: SignalType::Real,
                    params: Arc::new(GeneratorParams::new(1.0, 1000.0, 0.0, PLOT_SAMPLES)),
                    loop_enabled: true,
                },
            );
            ui.close();
        }

        if ui.button("File Source").clicked() {
            snarl.insert_node(
                pos,
                Node::FileSource {
                    path: String::new(),
                    loop_enabled: true,
                },
            );
            ui.close();
        }

        if ui.button("Sum").clicked() {
            snarl.insert_node(pos, Node::Sum);
            ui.close();
        }

        if ui.button("Gain").clicked() {
            snarl.insert_node(pos, Node::Gain(dsp::Gain::new(1.0)));
            ui.close();
        }

        if ui.button("File Sink").clicked() {
            snarl.insert_node(
                pos,
                Node::FileSink {
                    path: String::new(),
                },
            );
            ui.close();
        }

        if ui.button("Null Sink").clicked() {
            snarl.insert_node(pos, Node::NullSink);
            ui.close();
        }

        if ui.button("Audio Sink").clicked() {
            snarl.insert_node(pos, Node::AudioSink);
            ui.close();
        }

        if ui.button("Time Plot").clicked() {
            snarl.insert_node(pos, Node::TimePlot(None));
            ui.close();
        }

        if ui.button("FFT Plot").clicked() {
            snarl.insert_node(pos, Node::FftPlot(None));
            ui.close();
        }
    }

    fn connect(&mut self, from: &OutPin, to: &InPin, snarl: &mut Snarl<Node>) {
        snarl.drop_inputs(to.id);
        snarl.connect(from.id, to.id);
    }
}

enum Execution {
    Null {
        sink: dsp::NullSink,
        _file_thread: FileSinkThread,
    },
    Audio {
        sink: dsp::AudioSink,
        _file_thread: FileSinkThread,
    },
    Analytical {
        runtime: RuntimeGraph,
        frame: usize,
    },
}

struct GhostAnalyzer {
    graph: Snarl<Node>,
    execution: Option<Execution>,
}

impl GhostAnalyzer {
    fn start(&mut self) {
        let CompiledGraph {
            mut runtime,
            sample_rate,
            channels,
            file_writers,
            plot_readers,
            sink,
        } = graph_compiler::compile(&self.graph);

        for (id, reader) in plot_readers {
            let data = PlotData {
                reader,
                sample_rate,
            };

            match &mut self.graph[id] {
                Node::TimePlot(plot_data) => {
                    *plot_data = Some(data);
                }
                Node::FftPlot(plot_data) => {
                    *plot_data = Some(FftPlotData {
                        plot: data,
                        spectrum: dsp::Spectrum::new(PLOT_SAMPLES),
                    });
                }
                _ => unreachable!(),
            }
        }

        self.execution = Some(match sink {
            Some(OutputSink::Null) => {
                let file_thread = FileSinkThread::start(file_writers);

                Execution::Null {
                    sink: dsp::NullSink::start(move || {
                        runtime.process_next_block();
                        runtime.is_finished()
                    }),
                    _file_thread: file_thread,
                }
            }
            Some(OutputSink::Audio) => {
                let file_thread = FileSinkThread::start(file_writers);

                Execution::Audio {
                    sink: dsp::AudioSink::start(sample_rate, channels, move |output| {
                        runtime.process(output);
                        runtime.is_finished()
                    }),
                    _file_thread: file_thread,
                }
            }
            None => {
                runtime.process_window(0);

                Execution::Analytical { runtime, frame: 0 }
            }
        });
    }

    fn stop(&mut self) {
        self.execution = None;

        for node in self.graph.nodes_mut() {
            match node {
                Node::TimePlot(data) => *data = None,
                Node::FftPlot(data) => *data = None,
                _ => {}
            }
        }
    }
}

impl App for GhostAnalyzer {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let finished = match &self.execution {
            Some(Execution::Null { sink, .. }) => Some(sink.is_finished()),
            Some(Execution::Audio { sink, .. }) => Some(sink.is_finished()),
            _ => None,
        };

        if let Some(finished) = finished {
            if finished {
                self.stop();
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
            }
        }

        CentralPanel::default()
            .frame(Frame::central_panel(ui.style()).fill(Color32::from_rgb(9, 12, 18)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let running = self.execution.is_some();

                    if ui.add_enabled(!running, Button::new("Start")).clicked() {
                        self.start();
                    }

                    if ui.add_enabled(running, Button::new("Stop")).clicked() {
                        self.stop();
                    }

                    if let Some(Execution::Analytical { runtime, frame }) = &mut self.execution {
                        let max = runtime.max_window_start();

                        ui.scope(|ui| {
                            ui.spacing_mut().slider_width = 400.0;

                            if ui
                                .add(
                                    Slider::new(frame, 0..=max)
                                        .step_by(1.0)
                                        .drag_value_speed(1.0)
                                        .text("Frame"),
                                )
                                .changed()
                            {
                                runtime.process_window(*frame);
                            }
                        });
                    }
                });

                ui.separator();

                let mut style = SnarlStyle::new();
                style.bg_frame = Some(Frame::NONE);

                let widget = SnarlWidget::new().id_salt("graph").style(style);

                let analytical = match &self.execution {
                    Some(Execution::Analytical { .. }) => true,
                    Some(Execution::Null { .. } | Execution::Audio { .. }) => false,
                    None => !self
                        .graph
                        .node_ids()
                        .any(|(_, node)| matches!(node, Node::NullSink | Node::AudioSink)),
                };

                let mut viewer = GraphViewer {
                    analytical,
                    running: self.execution.is_some(),
                    params_changed: false,
                };

                widget.show(&mut self.graph, &mut viewer, ui);

                if viewer.params_changed
                    && let Some(Execution::Analytical { runtime, frame }) = &mut self.execution
                {
                    *frame = (*frame).min(runtime.max_window_start());

                    runtime.process_window(*frame);

                    ui.ctx().request_repaint();
                }

                if !ui.ctx().egui_wants_keyboard_input()
                    && ui.input(|input| input.key_pressed(Key::Delete))
                {
                    for node in widget.get_selected_nodes(ui) {
                        self.graph.remove_node(node);
                    }
                }
            });
    }
}

fn main() -> eframe::Result {
    eframe::run_native(
        "GhostAnalyzer",
        NativeOptions::default(),
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(Visuals::dark());
            Ok(Box::new(GhostAnalyzer {
                graph: Snarl::new(),
                execution: None,
            }))
        }),
    )
}
