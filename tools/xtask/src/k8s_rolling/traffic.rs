use crate::shutdown_load::load::{exchange, Outcome, Sample};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Recorded = (Sample, Vec<u8>);

pub struct Traffic {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<Vec<Recorded>>>,
}

impl Traffic {
    pub fn start(port: u16, threads: usize, pace: Duration) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let threads = (0..threads)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let mut samples = Vec::new();
                    while !stop.load(Ordering::Acquire) {
                        let start = Instant::now();
                        let reply = exchange(port, "GET", "/plugins", None);
                        let sample = Sample {
                            start,
                            end: Instant::now(),
                            outcome: reply.outcome,
                        };
                        let body = if reply.outcome == Outcome::Status(200) {
                            Vec::new()
                        } else {
                            reply.body
                        };
                        samples.push((sample, body));
                        std::thread::sleep(pace);
                    }
                    samples
                })
            })
            .collect();
        Self { stop, threads }
    }

    pub fn finish(mut self, restart: Instant) -> Vec<Sample> {
        self.stop.store(true, Ordering::Release);
        let mut recorded: Vec<Recorded> = std::mem::take(&mut self.threads)
            .into_iter()
            .flat_map(|thread| thread.join().expect("rolling traffic thread panicked"))
            .collect();
        recorded.sort_by_key(|(sample, _)| sample.start);
        recorded
            .into_iter()
            .map(|(sample, body)| {
                if sample.outcome != Outcome::Status(200) {
                    eprintln!(
                        "k8s-rolling: GET /plugins at {} rollout restart, duration {:?}, outcome {:?}, response body {:?}",
                        offset(sample.start, restart),
                        sample.end.duration_since(sample.start),
                        sample.outcome,
                        String::from_utf8_lossy(&body),
                    );
                }
                sample
            })
            .collect()
    }
}

impl Drop for Traffic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for thread in std::mem::take(&mut self.threads) {
            let _ = thread.join();
        }
    }
}

fn offset(at: Instant, restart: Instant) -> String {
    if at >= restart {
        format!("+{:?} after", at.duration_since(restart))
    } else {
        format!("-{:?} before", restart.duration_since(at))
    }
}
