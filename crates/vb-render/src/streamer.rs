//! Background brick loading.

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use vb_core::{BrickCoord, BrickSource};

pub type BrickKey = (u32, BrickCoord);
/// A brick read, raw (see [`BrickSource::raw_brick`]); `None` when the
/// source knows every element is zero.
pub type Arrival = (BrickKey, Option<Arc<[u8]>>);

#[derive(Default)]
struct Queue {
    pending: VecDeque<BrickKey>,
    in_flight: HashSet<BrickKey>,
    shutdown: bool,
}

/// Worker threads reading bricks from a [`BrickSource`]. Each
/// [`Streamer::request`] replaces the queue, so stale requests (from a view
/// the user already scrolled away from) are dropped instead of delaying
/// what is on screen now.
pub struct Streamer {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    rx: Receiver<Arrival>,
    workers: Vec<JoinHandle<()>>,
    source: Arc<dyn BrickSource>,
}

impl Streamer {
    pub fn new(source: Arc<dyn BrickSource>, threads: usize) -> Self {
        let held = source.clone();
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, rx): (Sender<Arrival>, _) = channel();
        let workers = (0..threads.max(1))
            .map(|_| {
                let (queue, tx, source) = (queue.clone(), tx.clone(), source.clone());
                std::thread::spawn(move || {
                    loop {
                        let key = {
                            let (lock, cv) = &*queue;
                            let mut q = lock.lock().unwrap();
                            loop {
                                if q.shutdown {
                                    return;
                                }
                                if let Some(k) = q.pending.pop_front() {
                                    q.in_flight.insert(k);
                                    break k;
                                }
                                q = cv.wait(q).unwrap();
                            }
                        };
                        let data = source.raw_brick(key.0, key.1);
                        queue.0.lock().unwrap().in_flight.remove(&key);
                        if tx.send((key, data)).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        Self {
            queue,
            rx,
            workers,
            source: held,
        }
    }

    /// Replace the queue with `keys` (in priority order), skipping bricks already being read.
    pub fn request(&self, keys: impl IntoIterator<Item = BrickKey>) {
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap();
        let in_flight = q.in_flight.clone();
        q.pending = keys
            .into_iter()
            .filter(|k| !in_flight.contains(k))
            .collect();
        let want: Vec<BrickKey> = q.pending.iter().copied().collect();
        cv.notify_all();
        drop(q);
        self.source.want(&want);
    }

    /// Bricks that have arrived, without waiting.
    pub fn poll(&self) -> Vec<Arrival> {
        self.rx.try_iter().collect()
    }

    /// Wait up to `timeout` for at least one brick.
    pub fn wait(&self, timeout: Duration) -> Vec<Arrival> {
        match self.rx.recv_timeout(timeout) {
            Ok(first) => {
                let mut v = vec![first];
                v.extend(self.rx.try_iter());
                v
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => Vec::new(),
        }
    }

    /// Whether any request is queued or being read.
    pub fn busy(&self) -> bool {
        let q = self.queue.0.lock().unwrap();
        !q.pending.is_empty() || !q.in_flight.is_empty()
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.queue;
            lock.lock().unwrap().shutdown = true;
            cv.notify_all();
        }
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
