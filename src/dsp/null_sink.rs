use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

pub struct NullSink {
    handle: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl NullSink {
    pub fn start(mut process: impl FnMut() -> bool + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();

        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                if process() {
                    break;
                }
            }
        });

        Self {
            handle: Some(handle),
            stop,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().unwrap().is_finished()
    }
}

impl Drop for NullSink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);

        if let Some(handle) = self.handle.take() {
            handle.join().unwrap();
        }
    }
}
