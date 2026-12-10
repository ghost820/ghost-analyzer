pub fn process(input: &[f32], output: &mut [f32], frame_width: usize, factor: usize, phase: usize) {
    for (index, frame) in output.chunks_exact_mut(frame_width).enumerate() {
        let offset = (phase + index) / factor * frame_width;

        frame.copy_from_slice(&input[offset..offset + frame_width]);
    }
}

pub fn plan(
    input_limit: usize,
    output_limit: usize,
    factor: usize,
    phase: usize,
) -> (usize, usize) {
    let output_frames = output_limit.min((input_limit * factor).saturating_sub(phase));
    let input_frames = (phase + output_frames) / factor;

    (input_frames, output_frames)
}

pub fn required_input_frames(output_frames: usize, factor: usize, phase: usize) -> usize {
    if output_frames == 0 {
        return 0;
    }

    (phase + output_frames).div_ceil(factor)
}
