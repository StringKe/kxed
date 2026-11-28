use kxed::prelude::{Deserialize, Serialize};
use kxed::task::TaskService;
use kxed_bench::resources::{capture, Sample as ProcessSample};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize)]
pub struct Sample {
    pub process: ProcessSample,
    pub started: BTreeMap<String, u64>,
    pub succeeded: BTreeMap<String, u64>,
    pub graph_phase_seconds: BTreeMap<String, f64>,
    pub graph_phase_observations: BTreeMap<String, u64>,
    /// 只有 SQL 后端的 group commit 写入口导出这组指标，其余后端为空。
    pub group_commit: BTreeMap<String, f64>,
}

fn group_commit(metrics: &str) -> Result<BTreeMap<String, f64>, String> {
    metrics
        .lines()
        .filter(|line| line.starts_with("kxed_task_group_commit_"))
        .map(|line| {
            let (name, value) = line.rsplit_once(' ').ok_or("malformed Task metric")?;
            let value: f64 = value.parse().map_err(|_| "non-numeric Task metric")?;
            Ok((name.to_owned(), value))
        })
        .collect()
}

pub async fn settled(service: &TaskService) -> Result<Sample, String> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let metrics = service.render_metrics();
            let errors = metric_sum(&metrics, "kxed_task_storage_error_total{")?;
            if errors != 0 {
                let operations: Vec<&str> = metrics
                    .lines()
                    .filter(|line| line.starts_with("kxed_task_storage_error_total{"))
                    .filter(|line| !line.ends_with(" 0"))
                    .collect();
                return Err(format!(
                    "Task recorded {errors} storage errors: {}",
                    operations.join(", ")
                ));
            }
            let mut idle = true;
            for name in [
                "kxed_task_ready_items ",
                "kxed_task_running_items ",
                "kxed_task_roots ",
                "kxed_task_children ",
            ] {
                idle &= metric_sum(&metrics, name)? == 0;
            }
            if idle {
                let started = ["normal", "map", "map_reduce"]
                    .into_iter()
                    .map(|mode| {
                        metric_sum(
                            &metrics,
                            &format!("kxed_task_start_total{{mode=\"{mode}\","),
                        )
                        .map(|count| (mode.to_owned(), count))
                    })
                    .collect::<Result<_, _>>()?;
                let succeeded = ["normal", "map", "map_reduce"]
                    .into_iter()
                    .map(|mode| {
                        metric_sum(&metrics, &succeeded_prefix(mode))
                            .map(|count| (mode.to_owned(), count))
                    })
                    .collect::<Result<_, _>>()?;
                let mut graph_phase_seconds = BTreeMap::new();
                let mut graph_phase_observations = BTreeMap::new();
                for phase in ["prepare", "map", "children", "reduce", "settle"] {
                    let prefix =
                        format!("kxed_task_graph_phase_seconds_total{{phase=\"{phase}\"}} ");
                    let seconds: f64 = metrics
                        .lines()
                        .find_map(|line| line.strip_prefix(&prefix))
                        .ok_or_else(|| format!("missing Task metric {prefix}"))?
                        .parse()
                        .map_err(|_| "invalid graph phase duration")?;
                    if !seconds.is_finite() || seconds < 0.0 {
                        return Err("invalid graph phase duration".into());
                    }
                    graph_phase_seconds.insert(phase.to_owned(), seconds);
                    graph_phase_observations.insert(
                        phase.to_owned(),
                        metric_sum(
                            &metrics,
                            &format!(
                                "kxed_task_graph_phase_observations_total{{phase=\"{phase}\"}} "
                            ),
                        )?,
                    );
                }
                return Ok(Sample {
                    process: capture()?,
                    started,
                    succeeded,
                    graph_phase_seconds,
                    graph_phase_observations,
                    group_commit: group_commit(&metrics)?,
                });
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| "Task execution resources did not settle within 5s".to_string())?
}

pub fn succeeded(service: &TaskService, mode: &str) -> Result<u64, String> {
    metric_sum(&service.render_metrics(), &succeeded_prefix(mode))
}

fn succeeded_prefix(mode: &str) -> String {
    format!("kxed_task_terminal_total{{mode=\"{mode}\",state=\"succeeded\"}}")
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
        let body = "kxed_task_storage_error_total{operation=\"claim\"} 2\n".to_owned()
            + "kxed_task_storage_error_total{operation=\"renew\"} 3\n";
        assert_eq!(
            metric_sum(&body, "kxed_task_storage_error_total{").unwrap(),
            5
        );
        assert!(metric_sum("", "kxed_task_running_items ").is_err());
        assert!(metric_sum("kxed_task_running_items NaN", "kxed_task_running_items ").is_err());
    }
}
