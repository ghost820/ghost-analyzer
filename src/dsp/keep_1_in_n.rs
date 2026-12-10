pub fn process(input: &[f32], output: &mut [f32], frame_width: usize, factor: usize, phase: usize) {
    let skip = skip_frames(factor, phase);

    let frames = input.chunks_exact(frame_width).skip(skip).step_by(factor);

    for (source, target) in frames.zip(output.chunks_exact_mut(frame_width)) {
        target.copy_from_slice(source);
    }
}

pub fn plan(
    input_limit: usize,
    output_limit: usize,
    factor: usize,
    phase: usize,
) -> (usize, usize) {
    let skip = skip_frames(factor, phase);

    let input_frames = input_limit.min(skip + output_limit * factor);
    let output_frames = input_frames.saturating_sub(skip).div_ceil(factor);

    (input_frames, output_frames)
}

pub fn required_input_frames(output_frames: usize, factor: usize, phase: usize) -> usize {
    if output_frames == 0 {
        return 0;
    }

    skip_frames(factor, phase) + (output_frames - 1) * factor + 1
}

fn skip_frames(factor: usize, phase: usize) -> usize {
    (factor - phase) % factor
}
