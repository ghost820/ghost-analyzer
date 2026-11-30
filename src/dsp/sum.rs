pub fn process(a: &[f32], b: &[f32], output: &mut [f32]) {
    for ((a, b), output) in a.iter().zip(b).zip(output.iter_mut()) {
        *output = *a + *b;
    }
}
