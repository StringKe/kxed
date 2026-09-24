use super::{RUN_LABEL, RUN_PREFIX};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// 同名容器只允许一个存活；代数区分同一名字的前后两次启动，旧句柄析构不会删掉新容器。
#[derive(Default)]
pub(in crate::launch) struct Registry {
    live: Mutex<HashMap<String, u64>>,
    generation: AtomicU64,
}

impl Registry {
    pub(in crate::launch) fn claim(&self, name: &str) -> u64 {
        let stale = self
            .live
            .lock()
            .expect("container registry")
            .contains_key(name);
        if stale {
            remove(&[name.to_owned()]);
        }
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.live
            .lock()
            .expect("container registry")
            .insert(name.to_owned(), generation);
        generation
    }

    /// `docker run --rm` 的 CLI 在容器删除后才返回，观察到退出即可注销。
    pub(in crate::launch) fn exited(&self, name: &str, generation: u64) {
        let mut live = self.live.lock().expect("container registry");
        if live.get(name) == Some(&generation) {
            live.remove(name);
        }
    }

    pub(in crate::launch) fn release(&self, name: &str, generation: u64) {
        let owned = {
            let mut live = self.live.lock().expect("container registry");
            live.get(name) == Some(&generation) && live.remove(name).is_some()
        };
        if owned {
            remove(&[name.to_owned()]);
        }
    }

    pub(in crate::launch) fn release_all(&self) {
        let names: Vec<_> = self
            .live
            .lock()
            .expect("container registry")
            .drain()
            .map(|(name, _)| name)
            .collect();
        if !names.is_empty() {
            remove(&names);
        }
    }
}

/// 上一次运行被中断时，同一前缀的容器仍占着名字、IP 与 cpuset。
pub(in crate::launch) fn remove_leftovers() -> Result<usize, String> {
    let ids: Vec<String> = output(&[
        "ps",
        "-aq",
        "--filter",
        &format!("label={RUN_LABEL}={RUN_PREFIX}"),
    ])?
    .split_whitespace()
    .map(str::to_owned)
    .collect();
    if !ids.is_empty() {
        remove(&ids);
    }
    Ok(ids.len())
}

fn remove(names: &[String]) {
    let _ = std::process::Command::new("docker")
        .args(["rm", "--force"])
        .args(names)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub(super) fn output(args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("docker {}: {error}", args[0]))?;
    if !output.status.success() {
        return Err(format!(
            "docker {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}
