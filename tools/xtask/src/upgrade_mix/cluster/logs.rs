use super::args::container;
use super::Cluster;
use crate::support;
use anyhow::Result;
use std::path::PathBuf;
use std::process::Command;

impl Cluster {
    pub(super) fn save_log(&mut self, index: usize) -> Result<()> {
        let output = Command::new("docker")
            .args(["logs", &container(index)])
            .output()?;
        self.saved += 1;
        let path = self
            .logs
            .path()
            .join(format!("{:03}-node-{index}.log", self.saved));
        let mut text = output.stdout;
        text.extend(output.stderr);
        std::fs::write(&path, text)?;
        Ok(())
    }

    /// 已停机容器的日志在停机时存下，运行中的这里现取一份。
    pub fn logs(&mut self) -> Result<Vec<PathBuf>> {
        let running: Vec<usize> = self
            .nodes
            .iter()
            .filter(|node| node.running)
            .map(|node| node.index)
            .collect();
        for index in running {
            self.save_log(index)?;
        }
        let mut logs: Vec<PathBuf> = std::fs::read_dir(self.logs.path())?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        logs.sort();
        Ok(logs)
    }

    pub fn print_logs(&mut self) {
        for log in self.logs().unwrap_or_default() {
            eprintln!(
                "=== {} ===\n{}",
                log.display(),
                support::failure_log_tail(&log)
            );
        }
    }
}
