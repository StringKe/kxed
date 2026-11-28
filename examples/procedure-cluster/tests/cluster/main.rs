//! 真实进程：task 位置的执行进程被 SIGKILL 后别的进程接管，作业只完成一次、结果不丢；
//! resident 位置在存活进程不足 quorum 时返回 503 `resident_unavailable`。
#![cfg(unix)]

mod node;

use node::{until, Cluster};

fn task(body: &str) -> String {
    let view: kxed::serde_json::Value = kxed::serde_json::from_str(body).expect("TaskRef JSON");
    view["task"].as_str().expect("signed task").to_owned()
}

#[test]
fn a_crashed_task_worker_is_replaced_and_the_job_finishes_once() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut cluster = Cluster::start(directory.path(), 2);
    let (status, body) = cluster.nodes[0]
        .request("POST", "/jobs", "ann", r#"{"name":"import"}"#)
        .expect("POST /jobs");
    assert_eq!(status, 200, "{body}");
    let task = task(&body);

    let first = until("a process starts the job", || {
        cluster
            .lines()
            .into_iter()
            .find(|(action, _, _)| action == "start")
            .map(|(_, _, pid)| pid)
    });
    let worker = cluster
        .nodes
        .iter()
        .position(|node| node.pid() == first)
        .expect("the job runs on a cluster node");
    drop(cluster.nodes.remove(worker));
    let survivor = &cluster.nodes[0];
    until("the survivor takes the job over", || {
        let started = cluster
            .lines()
            .into_iter()
            .filter(|(action, _, _)| action == "start")
            .count();
        (started >= 2).then_some(())
    });
    std::fs::write(&cluster.release, b"go").expect("release the job");

    let path = format!("/jobs/status?task={task}");
    let view = until("the job settles", || {
        let (status, body) = survivor.request("GET", &path, "ann", "").ok()?;
        assert_eq!(status, 200, "{body}");
        let view: kxed::serde_json::Value = kxed::serde_json::from_str(&body).ok()?;
        (view["status"] != "queued" && view["status"] != "running").then_some(view)
    });
    assert_eq!(view["status"], "succeeded", "{view}");
    assert_eq!(view["output"], kxed::serde_json::json!(survivor.pid()));
    let done: Vec<u32> = cluster
        .lines()
        .into_iter()
        .filter(|(action, _, _)| action == "done")
        .map(|(_, _, pid)| pid)
        .collect();
    assert_eq!(
        done,
        [survivor.pid()],
        "the job finishes exactly once, on the survivor"
    );

    let (status, _) = survivor
        .request("GET", &path, "bob", "")
        .expect("status as bob");
    assert_eq!(status, 404, "another user cannot read the task");
}

#[test]
fn a_resident_without_quorum_answers_503() {
    let directory = tempfile::tempdir().expect("tempdir");
    let mut cluster = Cluster::start(directory.path(), 3);
    let hits = until("the room answers", || {
        let (status, body) = cluster.nodes[0]
            .request("POST", "/rooms/lobby/hit", "ann", "")
            .ok()?;
        (status == 200).then(|| body.trim().parse::<u64>().expect("hit count"))
    });
    assert_eq!(hits, 1);

    let last = cluster.nodes.remove(2);
    cluster.nodes.clear();
    let body = until("the lone process reports missing quorum", || {
        let (status, body) = last.request("POST", "/rooms/lobby/hit", "ann", "").ok()?;
        (status == 503 && body.contains("resident_unavailable")).then_some(body)
    });
    assert!(body.contains("resident_unavailable"), "{body}");
}
