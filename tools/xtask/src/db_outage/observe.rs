//! 场景结束时汇总各进程的 Task 指标：重复执行、Lost 与存储时钟要在 PASS 时也留下数据，结算失败时与容器现场一起输出，才能判断失败是否伴随存储时钟跳变。

use super::client::Client;
use crate::rooms_cluster::client::series;
use anyhow::Result;
use std::fmt;
use std::path::PathBuf;

/// `kxed-runtime`（`task`）Redis 存储在回复 nonce 不符时写的 error 日志，与 `crates/runtime/src/task/storage/redis/scripts.rs` 的 `REPLY_MISMATCH` 一致。
const REPLY_MISMATCH: &str = "Redis reply does not belong to this call";

const COUNTERS: [(&str, &str); 9] = [
    (
        "lost",
        "kxed_task_terminal_total{mode=\"normal\",state=\"lost\"}",
    ),
    ("attempt_lost", "kxed_task_attempt_total{outcome=\"lost\"}"),
    (
        "generation_ignored",
        "kxed_task_settlement_ignore_total{reason=\"generation\"}",
    ),
    ("handoff", "kxed_task_handoff_total{outcome=\"released\"}"),
    (
        "read_not_found",
        "kxed_task_result_read_total{outcome=\"not_found\"}",
    ),
    (
        "lookup_not_found",
        "kxed_task_lookup_total{outcome=\"not_found\"}",
    ),
    (
        "read_expired",
        "kxed_task_result_read_total{outcome=\"expired\"}",
    ),
    (
        "clock_jump_forward",
        "kxed_task_storage_clock_jump_total{direction=\"forward\"}",
    ),
    (
        "clock_jump_backward",
        "kxed_task_storage_clock_jump_total{direction=\"backward\"}",
    ),
];
const OFFSET: &str = "kxed_task_storage_clock_offset_seconds";

#[derive(Default)]
pub struct Observed {
    counters: [f64; COUNTERS.len()],
    /// 各进程最近一次采样中绝对值最大的存储时钟偏差，秒。
    offset: f64,
    /// 各进程日志里回复错位的行数；非零说明客户端把别的调用的回复交给了这次调用。
    pub mismatch: usize,
}

impl Observed {
    pub fn collect(client: &Client, ports: &[(usize, u16)], logs: &[PathBuf]) -> Result<Self> {
        let mut observed = Self::default();
        for log in logs {
            let text = String::from_utf8_lossy(&std::fs::read(log)?).into_owned();
            observed.mismatch += text
                .lines()
                .filter(|line| line.contains(REPLY_MISMATCH))
                .count();
        }
        for &(_, port) in ports {
            let text = client.metrics(port)?;
            for (total, (_, name)) in observed.counters.iter_mut().zip(COUNTERS) {
                *total += series(&text, name)?;
            }
            let offset = series(&text, OFFSET)?;
            if offset.abs() > observed.offset.abs() {
                observed.offset = offset;
            }
        }
        Ok(observed)
    }
}

impl fmt::Display for Observed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for ((label, _), value) in COUNTERS.iter().zip(self.counters) {
            write!(formatter, "{label}={value} ")?;
        }
        write!(
            formatter,
            "reply_mismatch={} clock_offset={:.3}s",
            self.mismatch, self.offset
        )
    }
}
