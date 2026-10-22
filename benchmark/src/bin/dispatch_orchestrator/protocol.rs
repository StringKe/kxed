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

/// 一次 dispatch 调用的结局；`code` 与 `class` 为空表示成功，`pid` 是执行进程。
#[derive(Debug, Serialize, Deserialize)]
pub struct Outcome {
    pub code: Option<String>,
    pub class: Option<String>,
    pub pid: Option<u32>,
    pub elapsed_micros: u64,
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
    /// 后台发起 `count` 次一直不返回的调用，立即应答。
    Hold {
        count: u64,
    },
    /// 本进程已开始执行的 hold 调用数。
    Held,
    /// 等全部 hold 调用结束并返回结局。
    Outcomes,
    /// 一次立即返回执行进程 pid 的调用。
    Probe,
    Stop,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Ready { pid: u32 },
    Cluster { ready: bool },
    Observation(Observation),
    Measured(Measurement),
    Holding,
    Held(u64),
    Outcomes(Vec<Outcome>),
    Probed(Outcome),
    Stopped,
}
