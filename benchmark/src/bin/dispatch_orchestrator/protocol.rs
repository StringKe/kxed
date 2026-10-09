use kxed::prelude::{Deserialize, Serialize};
use kxed_bench::resources;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Tokio,
    Dispatch,
    LocalAsk,
    PeerAsk,
    /// Tokio 对照加参数与应答各一次业务载荷编解码往返（与 dispatch 同一编码函数），拆出编解码在本机 dispatch 里的份额。
    Codec,
    /// 参数与应答都是 `u64` 的 dispatch，对照结构体参数的编解码成本。
    NativeAdd,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Work {
    pub sequence: u64,
    pub compute: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Answer {
    pub sequence: u64,
    pub value: u64,
    pub pid: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Measurement {
    pub elapsed_micros: u64,
    pub latency_micros: Vec<u64>,
    pub answers: Vec<Answer>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Observation {
    pub completed: u64,
    pub resources: resources::Sample,
}

#[derive(Debug, Serialize, Deserialize)]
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
pub enum Reply {
    Ready { pid: u32 },
    Cluster { ready: bool },
    Observation(Observation),
    Measured(Measurement),
    Stopped,
}
