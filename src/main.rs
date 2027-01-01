mod dsp;
mod graph_compiler;

use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{
    Button, CentralPanel, Checkbox, Color32, ComboBox, DragValue, Frame, Key, Pos2, Slider,
    TextEdit, Ui, Visuals, vec2,
};
use eframe::{App, NativeOptions};
use egui_plot::{Legend, Line, Plot, PlotPoints, Points};
use egui_snarl::ui::{PinInfo, SnarlPin, SnarlStyle, SnarlViewer, SnarlWidget};
use egui_snarl::{InPin, NodeId, OutPin, Snarl};

use dsp::{
    FileSinkThread, GeneratorParams, LowPassFilterParams, PLOT_SAMPLES, PlotReader, RuntimeGraph,
    SampleRate, SignalType, Waveform,
};
use graph_compiler::{CompiledGraph, OutputSink};

enum Node {
    Generator {
        sample_rate: u32,
        signal_type: SignalType,
        params: Arc<GeneratorParams>,
        loop_enabled: bool,
    },
    FileSource {
        path: String,
        sample_rate: u32,
        loop_enabled: bool,
    },
    RealToComplex,
    ComplexToReal,
    Keep1InN {
        factor: usize,
    },
    Repeat {
        factor: usize,
    },
    Sum,
    Gain(dsp::Gain),
    LowPassFilter(Arc<LowPassFilterParams>),
    FileSink {
        path: String,
    },
    NullSink,
    AudioSink,
    TimePlot(Option<PlotData>),
    FftPlot(FftPlot),
    IqPlot(Option<PlotData>),
}

struct PlotData {
    reader: PlotReader,
    sample_rate: SampleRate,
    signal_type: SignalType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SpectrumMode {
    Amplitude,
    Magnitude,
    MagnitudeDb,
}

enum PlotSpectrum {
    Real(dsp::Spectrum),
    Complex(dsp::ComplexSpectrum),
}

struct FftPlot {
    mode: SpectrumMode,
    data: Option<FftPlotData>,
}

struct FftPlotData {
    plot: PlotData,
    spectrum: PlotSpectrum,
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
            Node::RealToComplex => "Real To Complex".into(),
            Node::ComplexToReal => "Complex To Real".into(),
            Node::Keep1InN { .. } => "Keep 1 In N".into(),
            Node::Repeat { .. } => "Repeat".into(),
            Node::Sum => "Sum".into(),
            Node::Gain(_) => "Gain".into(),
            Node::LowPassFilter(_) => "Low Pass Filter".into(),
            Node::FileSink { .. } => "File Sink".into(),
            Node::NullSink => "Null Sink".into(),
            Node::AudioSink => "Audio Sink".into(),
            Node::TimePlot(_) => "Time Plot".into(),
            Node::FftPlot(_) => "FFT Plot".into(),
            Node::IqPlot(_) => "IQ Plot".into(),
        }
    }

    fn inputs(&mut self, node: &Node) -> usize {
        match node {
            Node::Generator { .. } | Node::FileSource { .. } => 0,
            Node::RealToComplex | Node::Sum => 2,
            Node::ComplexToReal
            | Node::Keep1InN { .. }
            | Node::Repeat { .. }
            | Node::Gain(_)
            | Node::LowPassFilter(_)
            | Node::FileSink { .. }
            | Node::NullSink
            | Node::AudioSink
            | Node::TimePlot(_)
            | Node::FftPlot(_)
            | Node::IqPlot(_) => 1,
        }
    }

    fn outputs(&mut self, node: &Node) -> usize {
        match node {
            Node::Generator { .. }
            | Node::RealToComplex
            | Node::Keep1InN { .. }
            | Node::Repeat { .. }
            | Node::Sum
            | Node::Gain(_)
            | Node::LowPassFilter(_)
            | Node::FileSource { .. } => 1,
            Node::ComplexToReal => 2,
            Node::FileSink { .. }
            | Node::NullSink
            | Node::AudioSink
            | Node::TimePlot(_)
            | Node::FftPlot(_)
            | Node::IqPlot(_) => 0,
        }
    }

    fn show_input(
        &mut self,
        pin: &InPin,
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) -> impl SnarlPin + 'static {
        let label = match &snarl[pin.id.node] {
            Node::RealToComplex => match pin.id.input {
                0 => "I",
                1 => "Q",
                _ => unreachable!(),
            },
            _ => "In",
        };

        ui.label(label);
        PinInfo::default()
    }

    fn show_output(
        &mut self,
        pin: &OutPin,
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) -> impl SnarlPin + 'static {
        let label = match &snarl[pin.id.node] {
            Node::ComplexToReal => match pin.id.output {
                0 => "I",
                1 => "Q",
                _ => unreachable!(),
            },
            _ => "Out",
        };

        ui.label(label);
        PinInfo::default()
    }

    fn has_body(&mut self, node: &Node) -> bool {
        !matches!(
            node,
            Node::RealToComplex
                | Node::ComplexToReal
                | Node::Sum
                | Node::NullSink
                | Node::AudioSink
        )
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
                sample_rate,
                signal_type,
                params,
                loop_enabled,
            } => {
                ui.vertical(|ui| {
                    let mut waveform = params.waveform();

                    ui.add_enabled_ui(self.analytical || !self.running, |ui| {
                        ComboBox::from_id_salt(("waveform", node))
                            .selected_text(match waveform {
                                Waveform::Sine => "Sine",
                                Waveform::Impulse => "Impulse",
                                Waveform::Step => "Step",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut waveform, Waveform::Sine, "Sine");
                                ui.selectable_value(&mut waveform, Waveform::Impulse, "Impulse");
                                ui.selectable_value(&mut waveform, Waveform::Step, "Step");
                            });
                    });

                    if waveform != params.waveform() {
                        params.set_waveform(waveform);
                        self.params_changed = true;
                    }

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

                    ui.add_enabled(
                        !self.running,
                        DragValue::new(sample_rate)
                            .range(1..=u32::MAX)
                            .prefix("Sample rate: ")
                            .suffix(" Hz"),
                    );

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

                    if waveform == Waveform::Sine {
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
            Node::FileSource {
                path,
                sample_rate,
                loop_enabled,
            } => {
                ui.label("Path:");
                ui.add(TextEdit::singleline(path).min_size(vec2(300.0, 0.0)));

                ui.add_enabled(
                    !self.running,
                    DragValue::new(sample_rate)
                        .range(1..=u32::MAX)
                        .prefix("Sample rate: ")
                        .suffix(" Hz"),
                );

                if !self.analytical {
                    ui.add_enabled(!self.running, Checkbox::new(loop_enabled, "Loop"));
                }
            }
            Node::RealToComplex | Node::ComplexToReal | Node::Sum => {}
            Node::Keep1InN { factor } | Node::Repeat { factor } => {
                ui.add_enabled(
                    !self.running,
                    DragValue::new(factor)
                        .range(1..=usize::MAX)
                        .prefix("Factor: "),
                );
            }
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
            Node::LowPassFilter(params) => {
                let mut cutoff = params.cutoff_frequency();

                if ui
                    .add(
                        DragValue::new(&mut cutoff)
                            .speed(1.0)
                            .prefix("Cutoff: ")
                            .suffix(" Hz"),
                    )
                    .changed()
                {
                    params.set_cutoff_frequency(cutoff);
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
                    .map_or(48000.0, |data| data.sample_rate.as_f64());

                let (points, quadrature) = match data {
                    Some(data) => {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));

                        let samples = data.reader.read();

                        match data.signal_type {
                            SignalType::Real => {
                                let points = samples
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &sample)| [i as f64 / sample_rate, f64::from(sample)])
                                    .collect();

                                (points, None)
                            }
                            SignalType::Complex => {
                                let points = |component: usize| {
                                    samples
                                        .chunks_exact(2)
                                        .enumerate()
                                        .map(|(i, sample)| {
                                            [i as f64 / sample_rate, f64::from(sample[component])]
                                        })
                                        .collect()
                                };

                                (points(0), Some(points(1)))
                            }
                        }
                    }
                    None => (PlotPoints::default(), None),
                };

                let mut plot = Plot::new(("time_plot", node))
                    .width(300.0)
                    .height(150.0)
                    .x_axis_label("Time [s]");

                if quadrature.is_some() {
                    plot = plot.legend(Legend::default());
                }

                plot.show(ui, |plot_ui| {
                    plot_ui.set_plot_bounds_x(0.0..=PLOT_SAMPLES as f64 / sample_rate);
                    plot_ui.set_plot_bounds_y(-1.0..=1.0);

                    match quadrature {
                        Some(q) => {
                            plot_ui.line(Line::new("I", points));
                            plot_ui.line(Line::new("Q", q));
                        }
                        None => {
                            plot_ui.line(Line::new("Signal", points));
                        }
                    }
                });
            }
            Node::FftPlot(plot) => {
                ComboBox::from_id_salt(("spectrum_mode", node))
                    .selected_text(match plot.mode {
                        SpectrumMode::Amplitude => "Amplitude",
                        SpectrumMode::Magnitude => "Magnitude",
                        SpectrumMode::MagnitudeDb => "Magnitude (dB)",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut plot.mode, SpectrumMode::Amplitude, "Amplitude");
                        ui.selectable_value(&mut plot.mode, SpectrumMode::Magnitude, "Magnitude");
                        ui.selectable_value(
                            &mut plot.mode,
                            SpectrumMode::MagnitudeDb,
                            "Magnitude (dB)",
                        );
                    });

                let mode = plot.mode;
                let data = &mut plot.data;

                let sample_rate = data
                    .as_ref()
                    .map_or(48000.0, |data| data.plot.sample_rate.as_f64());

                let min_frequency = match data.as_ref().map(|data| data.plot.signal_type) {
                    Some(SignalType::Complex) => -sample_rate / 2.0,
                    _ => 0.0,
                };

                let frequency_step = sample_rate / PLOT_SAMPLES as f64;

                let points = match data {
                    Some(data) => {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));

                        let samples = data.plot.reader.read();

                        let point = |(i, value): (usize, f32)| {
                            let value = match mode {
                                SpectrumMode::MagnitudeDb => 20.0 * value.max(1e-6).log10(),
                                _ => value,
                            };

                            [min_frequency + i as f64 * frequency_step, f64::from(value)]
                        };

                        match (&mut data.spectrum, mode) {
                            (PlotSpectrum::Real(spectrum), SpectrumMode::Amplitude) => spectrum
                                .process_normalized(samples)
                                .enumerate()
                                .map(point)
                                .collect(),
                            (PlotSpectrum::Complex(spectrum), SpectrumMode::Amplitude) => spectrum
                                .process_normalized(samples)
                                .enumerate()
                                .map(point)
                                .collect(),
                            (PlotSpectrum::Real(spectrum), _) => {
                                spectrum.process(samples).enumerate().map(point).collect()
                            }
                            (PlotSpectrum::Complex(spectrum), _) => {
                                spectrum.process(samples).enumerate().map(point).collect()
                            }
                        }
                    }
                    None => PlotPoints::default(),
                };

                let plot = Plot::new(("fft_plot", node, mode))
                    .width(300.0)
                    .height(150.0)
                    .x_axis_label("Frequency [Hz]");

                let plot = match mode {
                    SpectrumMode::Amplitude => plot.y_axis_label("Amplitude"),
                    SpectrumMode::Magnitude => {
                        plot.y_axis_label("Magnitude").include_y(0.0).include_y(1.0)
                    }
                    SpectrumMode::MagnitudeDb => plot
                        .y_axis_label("Magnitude [dB]")
                        .include_y(-120.0)
                        .include_y(0.0),
                };

                plot.show(ui, |plot_ui| {
                    plot_ui.set_plot_bounds_x(min_frequency..=sample_rate / 2.0);

                    if mode == SpectrumMode::Amplitude {
                        plot_ui.set_plot_bounds_y(0.0..=1.0);
                    }

                    plot_ui.line(Line::new("Spectrum", points));
                });
            }
            Node::IqPlot(data) => {
                let points = match data {
                    Some(data) => {
                        ui.ctx().request_repaint_after(Duration::from_millis(16));

                        data.reader
                            .read()
                            .chunks_exact(2)
                            .map(|sample| [f64::from(sample[0]), f64::from(sample[1])])
                            .collect()
                    }
                    None => PlotPoints::default(),
                };

                Plot::new(("iq_plot", node))
                    .width(300.0)
                    .height(300.0)
                    .data_aspect(1.0)
                    .x_axis_label("I")
                    .y_axis_label("Q")
                    .show(ui, |plot_ui| {
                        plot_ui.set_plot_bounds_x(-1.0..=1.0);
                        plot_ui.set_plot_bounds_y(-1.0..=1.0);
                        plot_ui.points(Points::new("IQ", points).radius(2.0));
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
                    sample_rate: 48000,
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
                    sample_rate: 48000,
                    loop_enabled: true,
                },
            );
            ui.close();
        }

        if ui.button("Real To Complex").clicked() {
            snarl.insert_node(pos, Node::RealToComplex);
            ui.close();
        }

        if ui.button("Complex To Real").clicked() {
            snarl.insert_node(pos, Node::ComplexToReal);
            ui.close();
        }

        if ui.button("Keep 1 In N").clicked() {
            snarl.insert_node(pos, Node::Keep1InN { factor: 1 });
            ui.close();
        }

        if ui.button("Repeat").clicked() {
            snarl.insert_node(pos, Node::Repeat { factor: 1 });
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

        if ui.button("Low Pass Filter").clicked() {
            snarl.insert_node(
                pos,
                Node::LowPassFilter(Arc::new(LowPassFilterParams::new(1000.0))),
            );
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
            snarl.insert_node(
                pos,
                Node::FftPlot(FftPlot {
                    mode: SpectrumMode::Amplitude,
                    data: None,
                }),
            );
            ui.close();
        }

        if ui.button("IQ Plot").clicked() {
            snarl.insert_node(pos, Node::IqPlot(None));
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
        rate: SampleRate,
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
            output_format,
            file_writers,
            plot_readers,
            sink,
        } = graph_compiler::compile(&self.graph);

        for (id, reader, format) in plot_readers {
            let data = PlotData {
                reader,
                sample_rate: format.sample_rate,
                signal_type: format.signal_type,
            };

            match &mut self.graph[id] {
                Node::TimePlot(plot_data) | Node::IqPlot(plot_data) => {
                    *plot_data = Some(data);
                }
                Node::FftPlot(plot) => {
                    let spectrum = match data.signal_type {
                        SignalType::Real => PlotSpectrum::Real(dsp::Spectrum::new(PLOT_SAMPLES)),
                        SignalType::Complex => {
                            PlotSpectrum::Complex(dsp::ComplexSpectrum::new(PLOT_SAMPLES))
                        }
                    };

                    plot.data = Some(FftPlotData {
                        plot: data,
                        spectrum,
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
                let format = output_format.unwrap();
                let file_thread = FileSinkThread::start(file_writers);

                Execution::Audio {
                    sink: dsp::AudioSink::start(
                        format.sample_rate.as_u32(),
                        format.channels,
                        move |output| {
                            runtime.process(output);
                            runtime.is_finished()
                        },
                    ),
                    _file_thread: file_thread,
                }
            }
            None => {
                let rate = runtime.analytical_sample_rate();

                runtime.process_window(0, rate);

                Execution::Analytical {
                    runtime,
                    frame: 0,
                    rate,
                }
            }
        });
    }

    fn stop(&mut self) {
        self.execution = None;

        for node in self.graph.nodes_mut() {
            match node {
                Node::TimePlot(data) | Node::IqPlot(data) => *data = None,
                Node::FftPlot(plot) => plot.data = None,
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
                let mut style = SnarlStyle::new();
                style.bg_frame = Some(Frame::NONE);

                let widget = SnarlWidget::new().id_salt("graph").style(style);
                let selected_nodes = widget.get_selected_nodes(ui);

                ui.horizontal(|ui| {
                    let running = self.execution.is_some();

                    if ui.add_enabled(!running, Button::new("Start")).clicked() {
                        self.start();
                    }

                    if ui.add_enabled(running, Button::new("Stop")).clicked() {
                        self.stop();
                    }

                    if let Some(Execution::Analytical {
                        runtime,
                        frame,
                        rate: position_rate,
                    }) = &mut self.execution
                    {
                        let selected_rate =
                            selected_nodes
                                .iter()
                                .find_map(|&node| match &self.graph[node] {
                                    Node::TimePlot(Some(data)) | Node::IqPlot(Some(data)) => {
                                        Some(data.sample_rate)
                                    }
                                    Node::FftPlot(plot) => {
                                        plot.data.as_ref().map(|data| data.plot.sample_rate)
                                    }
                                    _ => None,
                                });

                        let rate = selected_rate.unwrap_or(*position_rate);
                        let max = runtime.max_window_start(rate);
                        let mut slider_frame =
                            dsp::convert_frames_floor(*frame, *position_rate, rate);

                        ui.scope(|ui| {
                            ui.spacing_mut().slider_width = 400.0;

                            if ui
                                .add_enabled(
                                    selected_rate.is_some(),
                                    Slider::new(&mut slider_frame, 0..=max)
                                        .step_by(1.0)
                                        .drag_value_speed(1.0)
                                        .text("Frame"),
                                )
                                .changed()
                            {
                                *frame = slider_frame;
                                *position_rate = rate;

                                runtime.process_window(*frame, *position_rate);
                            }
                        });
                    }
                });

                ui.separator();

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
                    && let Some(Execution::Analytical {
                        runtime,
                        frame,
                        rate,
                    }) = &mut self.execution
                {
                    *frame = (*frame).min(runtime.max_window_start(*rate));

                    runtime.process_window(*frame, *rate);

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
