use super::{RUN_LABEL, RUN_PREFIX};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const NAME_RELEASE: Duration = Duration::from_secs(10);

/// 同名容器只允许一个存活；代数区分同一名字的前后两次启动，前任句柄析构不会删掉新容器。
#[derive(Default)]
pub(in crate::launch) struct Registry {
    live: Mutex<HashMap<String, u64>>,
    generation: AtomicU64,
}

impl Registry {
    pub(in crate::launch) fn claim(&self, name: &str) -> Result<u64, String> {
        let stale = self
            .live
            .lock()
            .expect("container registry")
            .contains_key(name);
        if stale {
            remove(&[name.to_owned()]);
        }
        wait_name_free(name)?;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.live
            .lock()
            .expect("container registry")
            .insert(name.to_owned(), generation);
        Ok(generation)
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

/// 被 SIGKILL 的容器正在走 `--rm` 自动删除时，`docker rm --force` 立即返回而名字尚未释放，同名 `docker run` 会冲突。
fn wait_name_free(name: &str) -> Result<(), String> {
    let deadline = Instant::now() + NAME_RELEASE;
    loop {
        let present = std::process::Command::new("docker")
            .args(["container", "inspect", "--format", "{{.Id}}", name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("docker container inspect: {error}"))?
            .success();
        if !present {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "container name {name} is still in use {NAME_RELEASE:?} after its instance was released"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a docker daemon and KXED_BENCH_DOCKER_IMAGE"]
    fn a_claim_right_after_a_kill_waits_until_the_name_is_free() {
        let image = std::env::var("KXED_BENCH_DOCKER_IMAGE")
            .expect("KXED_BENCH_DOCKER_IMAGE names a local image that has sleep");
        let name = format!("kxed-bench-registry-test-{}", std::process::id());
        let registry = Registry::default();
        for round in 0..5 {
            output(&[
                "run", "--detach", "--rm", "--name", &name, &image, "sleep", "60",
            ])
            .unwrap_or_else(|error| panic!("round {round}: {error}"));
            output(&["kill", &name]).unwrap_or_else(|error| panic!("round {round}: {error}"));
            let generation = registry
                .claim(&name)
                .unwrap_or_else(|error| panic!("round {round}: {error}"));
            assert!(
                output(&["container", "inspect", &name]).is_err(),
                "round {round}: {name} still exists after claim"
            );
            registry.exited(&name, generation);
        }
    }
}
