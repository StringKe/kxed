use kxed::TaskService;
use kxed_bench::resources::capture;
pub use kxed_bench::resources::Sample;
use std::time::Duration;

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
