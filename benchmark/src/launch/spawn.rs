use super::{instance, DockerConfig, Instance, Launcher, Mode};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

pub struct Launch<'a> {
    pub(super) launcher: &'a Launcher,
    pub(super) index: usize,
    pub(super) program: PathBuf,
    pub(super) args: Vec<OsString>,
    pub(super) env: Vec<(String, OsString)>,
    pub(super) inherit_env: bool,
    pub(super) workdir: Option<PathBuf>,
    pub(super) stdio: [Stdio; 3],
}

impl Launch<'_> {
    pub fn arg(mut self, value: impl Into<OsString>) -> Self {
        self.args.push(value.into());
        self
    }

    pub fn env(mut self, key: &str, value: impl Into<OsString>) -> Self {
        self.env.push((key.to_owned(), value.into()));
        self
    }

    /// 只影响 local 模式；隔离模式的环境只来自显式设置。
    pub fn inherit_env(mut self) -> Self {
        self.inherit_env = true;
        self
    }

    pub fn workdir(mut self, directory: &Path) -> Self {
        self.workdir = Some(directory.to_path_buf());
        self
    }

    pub fn stdio(mut self, stdin: Stdio, stdout: Stdio, stderr: Stdio) -> Self {
        self.stdio = [stdin, stdout, stderr];
        self
    }

    pub fn spawn(self) -> Result<Instance, String> {
        let [stdin, stdout, stderr] = self.stdio;
        let (mut command, isolation) = match &self.launcher.mode {
            Mode::Local => {
                let mut command = tokio::process::Command::new(&self.program);
                if !self.inherit_env {
                    command.env_clear();
                }
                command
                    .args(&self.args)
                    .envs(self.env.iter().map(|(key, value)| (key, value)));
                if let Some(directory) = &self.workdir {
                    command.current_dir(directory);
                }
                (command, None)
            }
            Mode::Docker(config, registry) => {
                let args = config.run_args(
                    self.index,
                    &self.program,
                    &self.args,
                    &self.env,
                    self.workdir.as_deref(),
                )?;
                let name = DockerConfig::container(self.index);
                let generation = registry.claim(&name)?;
                let mut command = tokio::process::Command::new("docker");
                command.args(args);
                let container = instance::Container {
                    registry: registry.clone(),
                    name,
                    generation,
                };
                (command, Some(instance::Isolation::Container(container)))
            }
            Mode::Ssh(config) => {
                let command = config.command(
                    self.index,
                    &self.program,
                    &self.args,
                    &self.env,
                    self.workdir.as_deref(),
                )?;
                let target = config.target(self.index)?;
                (command, Some(instance::Isolation::Remote(target)))
            }
        };
        let child = command
            .stdin(stdin)
            .stdout(stdout)
            .stderr(stderr)
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("spawn instance {}: {error}", self.index))?;
        Ok(Instance::new(child, isolation))
    }
}
