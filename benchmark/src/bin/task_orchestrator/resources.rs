use kxed::serde::{Deserialize, Serialize};
use kxed::TaskService;
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Sample {
    pub pid: u32,
    pub cpu_micros: u64,
    pub peak_rss_bytes: u64,
}

pub async fn settled(service: &TaskService) -> Result<Sample, String> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let metrics = service.render_metrics();
            let errors = metric_sum(&metrics, "kxed_task_storage_errors_total{")?;
            if errors != 0 {
                return Err(format!("Task recorded {errors} storage errors"));
            }
            let mut idle = true;
            for name in [
                "kxed_task_ready_items ",
                "kxed_task_running ",
                "kxed_task_roots ",
                "kxed_task_children ",
            ] {
                idle &= metric_sum(&metrics, name)? == 0;
            }
            if idle {
                return capture();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "Task execution resources did not settle within 5s".to_string())?
}

fn metric_sum(metrics: &str, prefix: &str) -> Result<u64, String> {
    let mut sum = 0;
    let mut found = false;
    for line in metrics.lines().filter(|line| line.starts_with(prefix)) {
        let (_, value) = line.rsplit_once(' ').ok_or("malformed Task metric")?;
        sum += value
            .parse::<u64>()
            .map_err(|_| "non-integer Task metric")?;
        found = true;
    }
    if found {
        Ok(sum)
    } else {
        Err(format!("missing Task metric {prefix}"))
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn capture() -> Result<Sample, String> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // 成功返回才允许读取由内核初始化的 rusage。
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err(format!("getrusage: {}", std::io::Error::last_os_error()));
    }
    let usage = unsafe { usage.assume_init() };
    let cpu_micros = (usage.ru_utime.tv_sec as u64 + usage.ru_stime.tv_sec as u64) * 1_000_000
        + usage.ru_utime.tv_usec as u64
        + usage.ru_stime.tv_usec as u64;
    #[cfg(target_os = "macos")]
    let peak_rss_bytes = usage.ru_maxrss as u64;
    #[cfg(target_os = "linux")]
    let peak_rss_bytes = usage.ru_maxrss as u64 * 1024;
    Ok(Sample {
        pid: std::process::id(),
        cpu_micros,
        peak_rss_bytes,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn capture() -> Result<Sample, String> {
    Err("Task resource measurement requires macOS or Linux".into())
}

#[cfg(test)]
mod tests {
    use super::metric_sum;

    #[test]
    fn metrics_require_evidence_and_sum_all_label_sets() {
        let body = "kxed_task_storage_errors_total{operation=\"claim\"} 2\n".to_owned()
            + "kxed_task_storage_errors_total{operation=\"renew\"} 3\n";
        assert_eq!(
            metric_sum(&body, "kxed_task_storage_errors_total{").unwrap(),
            5
        );
        assert!(metric_sum("", "kxed_task_running ").is_err());
        assert!(metric_sum("kxed_task_running NaN", "kxed_task_running ").is_err());
    }
}
