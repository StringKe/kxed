use super::cluster::kube;
use anyhow::{Context, Result};
use std::process::{Child, Stdio};

struct PodLog {
    pod: String,
    child: Child,
    file: tempfile::NamedTempFile,
}

pub struct PodLogs {
    logs: Vec<PodLog>,
    passed: bool,
}

impl PodLogs {
    pub fn start(pods: &[String]) -> Result<Self> {
        let mut logs = Self {
            logs: Vec::new(),
            passed: false,
        };
        for pod in pods {
            let file = tempfile::NamedTempFile::new()?;
            let child = kube()
                .args([
                    "logs",
                    pod,
                    "--follow",
                    "--timestamps",
                    "--prefix",
                    "--tail=-1",
                    "--ignore-errors=false",
                ])
                .stdout(Stdio::from(file.as_file().try_clone()?))
                .stderr(Stdio::from(file.as_file().try_clone()?))
                .spawn()
                .with_context(|| format!("start log capture for {pod}"))?;
            logs.logs.push(PodLog {
                pod: pod.clone(),
                child,
                file,
            });
        }
        Ok(logs)
    }

    pub fn passed(&mut self) {
        self.passed = true;
    }
}

impl Drop for PodLogs {
    fn drop(&mut self) {
        for log in &mut self.logs {
            let _ = log.child.kill();
            if let Err(error) = log.child.wait() {
                eprintln!("FAIL: could not reap log capture for {}: {error}", log.pod);
            }
            if !self.passed {
                eprintln!("k8s-rolling: retained log for old Pod {}", log.pod);
                match std::fs::read_to_string(log.file.path()) {
                    Ok(text) => eprintln!("{text}"),
                    Err(error) => {
                        eprintln!("FAIL: could not read log for {}: {error}", log.pod);
                    }
                }
            }
        }
    }
}
