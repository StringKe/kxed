//! relay 子进程组：按各自的地址拉起 `sync_processes::relay_entry`，读它们写出的指标。

use super::{Endpoints, CHILD_METRICS, CHILD_PREFIX, CHILD_SCHEMA, DATABASE, ENGINE};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{SystemTime, UNIX_EPOCH};

/// 用例中途 panic 时子进程随 drop 结束，不留下持续轮询的孤儿进程。
pub struct Relays {
    children: Vec<Child>,
    metrics: Vec<PathBuf>,
    _dir: tempfile::TempDir,
}

impl Relays {
    /// 每个子进程连接各自的地址，分区场景据此把一个 relay 接到可切断的转发上。
    pub fn spawn(each: &[Endpoints]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut children = Vec::new();
        let mut metrics = Vec::new();
        for (index, ends) in each.iter().enumerate() {
            let path = dir.path().join(format!("relay-{index}.prom"));
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "sync_processes::relay_entry",
                    "--ignored",
                    "--nocapture",
                ])
                .env(DATABASE, &ends.database)
                .env(ENGINE, &ends.engine)
                .env(CHILD_SCHEMA, &ends.schema)
                .env(CHILD_PREFIX, &ends.prefix)
                .env(CHILD_METRICS, &path)
                .spawn()
                .unwrap();
            children.push(child);
            metrics.push(path);
        }
        Self {
            children,
            metrics,
            _dir: dir,
        }
    }

    pub fn kill(&mut self, index: usize) {
        self.children[index].kill().unwrap();
        self.children[index].wait().unwrap();
    }

    pub fn signal(&self, index: usize, name: &str) {
        let pid = self.children[index].id().to_string();
        let status = Command::new("kill").args([name, &pid]).status().unwrap();
        assert!(status.success(), "kill {name}");
    }

    /// 子进程最近一次写出的指标中名称匹配、含 `label` 片段的序列之和；文件尚未写出时为 0。
    pub fn metric(&self, index: usize, name: &str, label: &str) -> f64 {
        metric(&self.metrics[index], name, label)
    }

    pub fn count(&self) -> usize {
        self.children.len()
    }
}

impl Drop for Relays {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn metric(path: &Path, name: &str, label: &str) -> f64 {
    let Ok(text) = std::fs::read_to_string(path) else {
        return 0.0;
    };
    let labelled = format!("{name}{{");
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.rsplit_once(' '))
        .filter(|(series, _)| {
            (*series == name || series.starts_with(&labelled)) && series.contains(label)
        })
        .map(|(_, value)| value.parse::<f64>().unwrap())
        .sum()
}

/// 与子进程写进 `kxed_search_sync_relay_last_success_timestamp_seconds` 的墙钟同源。
pub fn wall_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}
