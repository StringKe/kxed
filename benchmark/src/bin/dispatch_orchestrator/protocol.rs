use kxed::serde::{Deserialize, Serialize};
use kxed_bench::resources;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde", rename_all = "snake_case")]
pub enum Mode {
    Tokio,
    Dispatch,
    LocalAsk,
    PeerAsk,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Work {
    pub sequence: u64,
    pub compute: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Answer {
    pub sequence: u64,
    pub value: u64,
    pub pid: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Measurement {
    pub elapsed_micros: u64,
    pub latency_micros: Vec<u64>,
    pub answers: Vec<Answer>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Observation {
    pub completed: u64,
    pub resources: resources::Sample,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub enum Command {
    Cluster,
    Reset,
    Run {
        mode: Mode,
        compute: bool,
        first: u64,
        count: u64,
        window: usize,
    },
    Report,
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub enum Reply {
    Ready { pid: u32 },
    Cluster { ready: bool },
    Observation(Observation),
    Measured(Measurement),
    Stopped,
}
