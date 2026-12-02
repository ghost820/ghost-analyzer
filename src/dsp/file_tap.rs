use rtrb::{Consumer, Producer, RingBuffer};

pub struct FileTap {
    producer: Producer<f32>,
}

impl FileTap {
    pub fn new(capacity: usize) -> (Self, Consumer<f32>) {
        let (producer, consumer) = RingBuffer::new(capacity);

        (Self { producer }, consumer)
    }

    pub fn process(&mut self, input: &[f32]) {
        self.producer.push_entire_slice(input).unwrap();
    }
}
