use crate::plugin::PLUGIN_SHUTDOWN_DEADLINE;
use crate::runtime::FABRIC_SHUTDOWN_DEADLINE;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 信号投递、调度与进程收尾的余量，见 SPEC 第 13 节。
const EXIT_MARGIN: Duration = Duration::from_secs(5);

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(dir: &Path, name: &str, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, name, found);
        } else if path.file_name().is_some_and(|file| file == name) {
            found.push(path);
        }
    }
}

fn values(path: &Path, key: &str) -> Vec<u64> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter_map(|line| line.trim().strip_prefix(key))
        .map(|value| {
            let digits: String = value.chars().filter(char::is_ascii_digit).collect();
            digits.parse().unwrap()
        })
        .collect()
}

/// 部署示例写死的进程退出窗口必须覆盖 SIGTERM 摘流段、plugin 窗口、Fabric 收尾与余量；调整代码里的停机窗口时这里先失败。
/// 摘流等待由进程自身完成，无需在 Kubernetes 清单中额外配置 `preStop` sleep。
#[test]
fn deploy_stop_windows_cover_the_shutdown_deadlines() {
    let drain_delay = crate::runtime::TransportLimits::default()
        .shutdown
        .drain_delay;
    let required = drain_delay + PLUGIN_SHUTDOWN_DEADLINE + FABRIC_SHUTDOWN_DEADLINE + EXIT_MARGIN;
    let root = repository();
    let mut windows = Vec::new();
    let mut compose = Vec::new();
    files(&root.join("deploy/compose"), "compose.yaml", &mut compose);
    for path in &compose {
        for seconds in values(path, "stop_grace_period:") {
            windows.push((path.clone(), Duration::from_secs(seconds)));
        }
    }
    let service = root.join("deploy/ec2/kxed.service");
    for seconds in values(&service, "TimeoutStopSec=") {
        windows.push((service.clone(), Duration::from_secs(seconds)));
    }
    let mut manifests = Vec::new();
    for name in [
        "deployment.yaml",
        "background-deployment.yaml",
        "public-deployment.yaml",
    ] {
        files(&root.join("deploy/k8s"), name, &mut manifests);
    }
    for path in &manifests {
        for seconds in values(path, "terminationGracePeriodSeconds:") {
            windows.push((path.clone(), Duration::from_secs(seconds)));
        }
    }
    assert!(
        windows.len() >= 15,
        "found only {} stop windows",
        windows.len()
    );
    for (path, window) in windows {
        assert!(
            window >= required,
            "{} allows {window:?}, below {required:?}",
            path.display()
        );
    }
}
