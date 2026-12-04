pub fn real_to_complex(i: &[f32], q: &[f32], output: &mut [f32]) {
    for ((&i, &q), sample) in i.iter().zip(q).zip(output.chunks_exact_mut(2)) {
        sample[0] = i;
        sample[1] = q;
    }
}

pub fn complex_to_real(input: &[f32], i: &mut [f32], q: &mut [f32]) {
    for ((sample, i), q) in input.chunks_exact(2).zip(i).zip(q) {
        *i = sample[0];
        *q = sample[1];
    }
}
