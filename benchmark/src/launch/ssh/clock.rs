//! 各主机墙钟相对控制器的偏差：按墙钟时间戳跨实例比较先后的场景（T-DS）只在偏差可忽略时才有意义，所以由控制器实测，而不是假定主机已经对时。

use super::{SshConfig, Target, SSH_OPTIONS};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SAMPLES: usize = 9;

/// 一次测量：远端读数相对本机往返中点的偏差，以及这个中点假设带来的不确定度（往返的一半）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sample {
    pub offset_micros: i64,
    pub uncertainty_micros: u64,
}

impl SshConfig {
    /// 全部主机里 `|偏差| + 不确定度` 的最大值，是任意两台机器的时间戳互相比较时的误差上界的一半。
    pub(crate) fn clock_error_bound(&self) -> Result<Duration, String> {
        let control = std::env::temp_dir().join(format!("kxed-bench-clock-{}", std::process::id()));
        std::fs::create_dir_all(&control).map_err(|error| error.to_string())?;
        let mut worst = 0_u64;
        for target in &self.targets {
            let sample = measure(target, &control)?;
            worst = worst.max(sample.offset_micros.unsigned_abs() + sample.uncertainty_micros);
        }
        let _ = std::fs::remove_dir_all(&control);
        Ok(Duration::from_micros(worst))
    }
}

/// 复用一条 ssh 连接做多次读数，往返只剩网络与一次 `date`；取往返最短的一次，它的中点假设最可信。
fn measure(target: &Target, control: &std::path::Path) -> Result<Sample, String> {
    let mut best: Option<Sample> = None;
    for _ in 0..SAMPLES {
        let before = now_micros();
        let output = Command::new("ssh")
            .args(SSH_OPTIONS)
            .args(["-o", "ControlMaster=auto", "-o", "ControlPersist=5s", "-o"])
            .arg(format!("ControlPath={}/%C", control.display()))
            .arg(&target.destination)
            .arg("date +%s%N")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("ssh {}: {error}", target.destination))?;
        let after = now_micros();
        if !output.status.success() {
            return Err(format!(
                "ssh {} date: {}",
                target.destination,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let remote: i64 = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<i64>()
            .map_err(|error| format!("{} printed a bad date: {error}", target.destination))?;
        let sample = sample(before, after, remote / 1_000);
        if best.is_none_or(|current| sample.uncertainty_micros < current.uncertainty_micros) {
            best = Some(sample);
        }
    }
    best.ok_or_else(|| "no clock sample".into())
}

pub(super) fn sample(before: i64, after: i64, remote_micros: i64) -> Sample {
    Sample {
        offset_micros: remote_micros - (before + after) / 2,
        uncertainty_micros: after.saturating_sub(before).unsigned_abs() / 2,
    }
}

fn now_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_micros() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_taken_against_the_round_trip_midpoint() {
        let measured = sample(1_000_000, 1_020_000, 1_510_000);
        assert_eq!(measured.offset_micros, 500_000);
        assert_eq!(measured.uncertainty_micros, 10_000);
        let behind = sample(1_000_000, 1_004_000, 997_000);
        assert_eq!(behind.offset_micros, -5_000);
    }
}
