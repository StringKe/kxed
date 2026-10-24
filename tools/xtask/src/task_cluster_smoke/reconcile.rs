//! 房间对账 Task 带亲和，领取记录的进程与房间所在进程不同时这次执行经 Fabric 转发；它先写检查点再推迟，
//! 推迟后的运行读回检查点。声明不重试，转发执行里检查点或推迟失败会让这次请求得到 500。

use super::spawn::{http_a, http_b, ClusterNodes};
use super::{app_counter, body_text, json_u64, post};
use anyhow::{ensure, Result};

/// 每次领取约有一半概率落在房间所在进程之外；16 个房间共 32 次领取全部不转发的概率可以忽略。
const ROOMS: usize = 16;
const FORWARDED: &str = "kxed_task_remote_execute_total{outcome=\"executed\"}";

pub(super) fn assert_forwarded_checkpoint_and_snooze(nodes: &ClusterNodes) -> Result<()> {
    let processes = [nodes.process_a.id(), nodes.process_b.id()];
    let before = forwarded_attempts()?;
    for index in 0..ROOMS {
        let room = format!("reconcile-{index}");
        let response = post(http_a(), &format!("/rooms/{room}/reconcile"))?;
        let body = body_text(&response)?;
        ensure!(
            response.status == 200,
            "reconcile {room} returned {} body {body}",
            response.status
        );
        let checkpointed = json_u64(&body, "checkpointed_by")?;
        let resumed = json_u64(&body, "resumed_by")?;
        ensure!(
            checkpointed == resumed,
            "room {room} resumed on process {resumed} from a checkpoint written by process {checkpointed}"
        );
        ensure!(
            processes.iter().any(|pid| u64::from(*pid) == resumed),
            "room {room} ran on process {resumed}, which is neither cluster node {processes:?}"
        );
    }
    let forwarded = forwarded_attempts()? - before;
    ensure!(
        forwarded >= 2.0,
        "{ROOMS} reconcile Tasks forwarded only {forwarded} attempts, so the forwarded checkpoint path was not exercised"
    );
    Ok(())
}

fn forwarded_attempts() -> Result<f64> {
    Ok(app_counter(http_a(), FORWARDED)? + app_counter(http_b(), FORWARDED)?)
}
