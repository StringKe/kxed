//! 稳态饱和模式：提交端在预热与测量窗口内始终保持在途窗口满载。Normal 统计窗口内完成且通过校验的任务，
//! MapReduce 统计各进程窗口内成功的 child；窗口关闭后排空并逐个校验全部已提交任务。

pub mod check;
pub mod run;

use kxed::serde::{Deserialize, Serialize};

pub const MODES: [&str; 2] = ["normal_sustained", "map_reduce_sustained"];
pub const WARMUP_MS: u64 = 1_000;
const DEFAULT_WINDOW_MS: u64 = 3_000;
/// 控制器要先把 CPU 采样窗口发给全部进程，再让提交端开始预热。
const LEAD_MS: u64 = 200;

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Sustained {
    pub warmup_seconds: f64,
    pub window_seconds: f64,
    pub drain_seconds: f64,
    pub submitted: u64,
    pub results: Vec<Completed>,
}

/// 一个已排空的任务：Normal 的 `value` 是计算结果，MapReduce root 的 `value` 是分区校验和。
#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Completed {
    pub sequence: u64,
    pub value: u64,
    pub workers: Vec<(u32, u64)>,
    pub latency_micros: u64,
    pub in_window: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub start_ms: u64,
    pub warmup_ms: u64,
    pub window_ms: u64,
}

impl Window {
    pub fn schedule(window_ms: u64) -> Self {
        Self {
            start_ms: kxed_bench::epoch_ms() + LEAD_MS,
            warmup_ms: WARMUP_MS,
            window_ms,
        }
    }

    pub fn open_ms(&self) -> u64 {
        self.start_ms + self.warmup_ms
    }

    pub fn close_ms(&self) -> u64 {
        self.open_ms() + self.window_ms
    }

    pub fn command(&self, mode: &str) -> String {
        format!(
            "{mode} {} {} {}",
            self.start_ms, self.warmup_ms, self.window_ms
        )
    }

    pub fn decode(fields: &[&str]) -> Result<Self, String> {
        let parsed = fields
            .iter()
            .map(|field| field.parse::<u64>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "invalid sustained window")?;
        match parsed.as_slice() {
            [start_ms, warmup_ms, window_ms] if *window_ms > 0 => Ok(Self {
                start_ms: *start_ms,
                warmup_ms: *warmup_ms,
                window_ms: *window_ms,
            }),
            _ => Err("sustained window needs start, warmup and window milliseconds".into()),
        }
    }
}

pub fn window_ms() -> Result<u64, String> {
    match std::env::var("KXED_TASK_BENCH_SUSTAINED_MS") {
        Ok(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| (500..=600_000).contains(value))
            .ok_or("KXED_TASK_BENCH_SUSTAINED_MS must be 500..=600000".into()),
        Err(std::env::VarError::NotPresent) => Ok(DEFAULT_WINDOW_MS),
        Err(_) => Err("invalid KXED_TASK_BENCH_SUSTAINED_MS".into()),
    }
}

pub fn partitions(mode: &str) -> u64 {
    if mode == "map_reduce_sustained" {
        crate::workload::CHILDREN
    } else {
        1
    }
}
