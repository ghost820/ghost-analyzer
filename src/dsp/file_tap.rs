use std::thread;
use std::time::Duration;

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

    pub fn wait_for_space(&self, count: usize) {
        while self.producer.slots() < count {
            thread::sleep(Duration::from_millis(1));
        }
    }
}
