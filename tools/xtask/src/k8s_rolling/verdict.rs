use super::Submission;
use super::watch::{Event, epoch_seconds, name, terminated};
use crate::shutdown_load::load::{Outcome, Sample, longest_gap, tally};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

const MAX_GAP: Duration = Duration::from_secs(2);

/// 旧 Pod 由 kubelet 写出 terminated：退出码 0，从删除请求到容器结束不短于摘流等待（证明进程收到 SIGTERM 后先撤回 readiness 再收尾）、不长于宽限期。
pub fn pods(events: &[Event], old: &[String], drain_delay: i64, grace: i64) -> Result<()> {
    for pod in old {
        let state = events
            .iter()
            .rev()
            .filter(|event| name(&event.object) == pod)
            .find_map(|event| terminated(&event.object))
            .with_context(|| format!("no terminated state was observed for old Pod {pod}"))?;
        let deleting = events
            .iter()
            .map(|event| &event.object)
            .find(|object| {
                name(object) == pod && object["metadata"]["deletionTimestamp"].is_string()
            })
            .with_context(|| format!("old Pod {pod} never carried a deletionTimestamp"))?;
        let period = deleting["metadata"]["deletionGracePeriodSeconds"]
            .as_i64()
            .unwrap_or(-1);
        ensure!(
            period == grace,
            "old Pod {pod} was deleted with grace {period}s, the Deployment sets {grace}s"
        );
        let timestamp = |value: &Value| value.as_str().and_then(epoch_seconds);
        let requested = timestamp(&deleting["metadata"]["deletionTimestamp"])
            .context("unreadable deletionTimestamp")?
            - period;
        let finished = timestamp(&state["finishedAt"]).context("unreadable finishedAt")?;
        let code = state["exitCode"].as_i64().unwrap_or(-1);
        let took = finished - requested;
        println!(
            "k8s-rolling: old Pod {pod} exit code {code}, {took}s from delete request to container exit (drain delay {drain_delay}s, grace {grace}s), reason {}",
            state["reason"].as_str().unwrap_or("-")
        );
        ensure!(code == 0, "old Pod {pod} exited with code {code}");
        ensure!(
            (drain_delay..=grace).contains(&took),
            "old Pod {pod} took {took}s to exit, outside [{drain_delay}s, {grace}s]"
        );
    }
    Ok(())
}

fn readiness(slices: &[Event]) -> BTreeMap<String, Vec<(Instant, bool)>> {
    let mut ready_by_slice: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut changes: BTreeMap<String, Vec<(Instant, bool)>> = BTreeMap::new();
    for event in slices {
        let ready: BTreeSet<String> = if event.kind == "DELETED" {
            BTreeSet::new()
        } else {
            event.object["endpoints"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|endpoint| {
                    endpoint["conditions"]["ready"] == true
                        && endpoint["conditions"]["terminating"] != true
                })
                .filter_map(|endpoint| endpoint["targetRef"]["name"].as_str().map(str::to_owned))
                .collect()
        };
        ready_by_slice.insert(name(&event.object).to_owned(), ready);
        let all: BTreeSet<&String> = ready_by_slice.values().flatten().collect();
        let known: Vec<String> = changes
            .keys()
            .cloned()
            .chain(all.iter().map(|pod| (*pod).clone()))
            .collect();
        for pod in known {
            let now = all.contains(&pod);
            let history = changes.entry(pod).or_default();
            if history.last().map(|(_, state)| *state) != Some(now) {
                history.push((event.seen, now));
            }
        }
    }
    changes
}

/// 旧 Pod 从 Service 摘除要在进程的摘流等待结束前传播到 EndpointSlice，停止接纳才不会早于摘除；新 Pod 由 readiness 探针加入。
pub fn endpoints(
    pod_events: &[Event],
    slices: &[Event],
    old: &[String],
    drain_delay: Duration,
) -> Result<()> {
    let changes = readiness(slices);
    for pod in old {
        let deleted = pod_events
            .iter()
            .find(|event| {
                name(&event.object) == pod
                    && event.object["metadata"]["deletionTimestamp"].is_string()
            })
            .map(|event| event.seen)
            .with_context(|| format!("the Pod watch never saw old Pod {pod} being deleted"))?;
        let removed = changes
            .get(pod)
            .and_then(|history| history.iter().find(|(_, ready)| !ready))
            .map(|(seen, _)| *seen)
            .with_context(|| format!("old Pod {pod} never left the ready endpoints"))?;
        let lag = removed.saturating_duration_since(deleted);
        println!(
            "k8s-rolling: old Pod {pod} left the ready endpoints {lag:?} after its deletion was observed"
        );
        ensure!(
            lag < drain_delay,
            "endpoint removal of {pod} took {lag:?}, not inside the {drain_delay:?} drain delay"
        );
    }
    for (pod, history) in changes.iter().filter(|(pod, _)| !old.contains(pod)) {
        if let Some((seen, _)) = history.iter().find(|(_, ready)| *ready) {
            println!(
                "k8s-rolling: new Pod {pod} joined the ready endpoints at +{:?}",
                seen.duration_since(slices[0].seen)
            );
        }
    }
    Ok(())
}

/// 滚动期间经 NodePort 发出的全部请求只允许 200。出现其他结局时报告数量、时间窗与相对 rollout 的位置后判失败。
pub fn traffic(samples: &[Sample], restart: Instant) -> Result<()> {
    let counts = tally(samples.iter());
    let failures: Vec<&Sample> = samples
        .iter()
        .filter(|sample| sample.outcome != Outcome::Status(200))
        .collect();
    let gap = longest_gap(samples);
    println!(
        "k8s-rolling: {} requests through the NodePort, outcomes {counts:?}, longest gap between successes {gap:?}",
        samples.len()
    );
    if let (Some(first), Some(last)) = (failures.first(), failures.last()) {
        let offset = |at: Instant| at.saturating_duration_since(restart);
        bail!(
            "{} requests failed between +{:?} and +{:?} after rollout restart (window {:?}): {counts:?}",
            failures.len(),
            offset(first.start),
            offset(last.end),
            last.end.saturating_duration_since(first.start)
        );
    }
    ensure!(
        gap <= MAX_GAP,
        "load saw no successful response for {gap:?} during the rollout"
    );
    ensure!(
        samples.len() >= 100,
        "load sent too few requests: {}",
        samples.len()
    );
    Ok(())
}

pub fn submissions(submitted: &[Submission], restart: Instant) -> Result<Vec<String>> {
    let ids: Vec<String> = submitted
        .iter()
        .filter_map(|submission| submission.result.clone().ok())
        .collect();
    let failures: Vec<String> = submitted
        .iter()
        .filter_map(|submission| {
            let error = submission.result.as_ref().err()?;
            Some(format!(
                "+{:?}: {error}",
                submission.start.saturating_duration_since(restart)
            ))
        })
        .collect();
    println!(
        "k8s-rolling: {} Task submits through the NodePort, {} failed",
        submitted.len(),
        failures.len()
    );
    ensure!(
        failures.is_empty(),
        "Task submits failed relative to rollout restart:\n{}",
        failures.join("\n")
    );
    ensure!(
        !ids.is_empty(),
        "no persistent Task was submitted during the rollout"
    );
    Ok(ids)
}
