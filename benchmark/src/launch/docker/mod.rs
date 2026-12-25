mod env;
mod netfilter;
mod registry;

use super::vars::{absolute, optional, required};
use env::{Volume, memory, number, online_cpus, parse_subnet, parse_volumes, positive};
pub(super) use registry::{Registry, remove_leftovers};
use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

pub(super) const RUN_PREFIX: &str = "kxed-bench-app";
const RUN_LABEL: &str = "kxed.bench.run";
const FIRST_HOST_OFFSET: u32 = 10;

pub(super) const VARIABLES: [&str; 10] = [
    "KXED_BENCH_DOCKER_IMAGE",
    "KXED_BENCH_DOCKER_NETFILTER_IMAGE",
    "KXED_BENCH_DOCKER_NETWORK",
    "KXED_BENCH_DOCKER_SUBNET",
    "KXED_BENCH_DOCKER_CPUS_PER_NODE",
    "KXED_BENCH_DOCKER_CPU_BASE",
    "KXED_BENCH_DOCKER_MEMORY",
    "KXED_BENCH_DOCKER_VOLUMES",
    "KXED_BENCH_DOCKER_BINARY_DIR",
    "KXED_BENCH_SHARED_DIR",
];

pub(super) struct DockerConfig {
    image: String,
    netfilter_image: Option<String>,
    network: String,
    subnet: (u32, u8),
    cpus_per_node: usize,
    cpu_base: usize,
    online_cpus: Option<usize>,
    memory: Option<String>,
    volumes: Vec<Volume>,
    binary_dir: PathBuf,
    shared_dir: Option<PathBuf>,
}

impl DockerConfig {
    pub(super) fn from_env() -> Result<Self, String> {
        let config = Self {
            image: required("KXED_BENCH_DOCKER_IMAGE")?,
            netfilter_image: optional("KXED_BENCH_DOCKER_NETFILTER_IMAGE")?,
            network: required("KXED_BENCH_DOCKER_NETWORK")?,
            subnet: parse_subnet(&required("KXED_BENCH_DOCKER_SUBNET")?)?,
            cpus_per_node: match optional("KXED_BENCH_DOCKER_CPUS_PER_NODE")? {
                Some(value) => {
                    number("KXED_BENCH_DOCKER_CPUS_PER_NODE", &value).and_then(positive)?
                }
                None => 1,
            },
            cpu_base: number(
                "KXED_BENCH_DOCKER_CPU_BASE",
                &required("KXED_BENCH_DOCKER_CPU_BASE")?,
            )?,
            online_cpus: online_cpus(),
            memory: optional("KXED_BENCH_DOCKER_MEMORY")?
                .map(memory)
                .transpose()?,
            volumes: optional("KXED_BENCH_DOCKER_VOLUMES")?
                .map(|value| parse_volumes(&value))
                .transpose()?
                .unwrap_or_default(),
            binary_dir: absolute(
                "KXED_BENCH_DOCKER_BINARY_DIR",
                optional("KXED_BENCH_DOCKER_BINARY_DIR")?
                    .unwrap_or_else(|| "/target/release".into()),
            )?,
            shared_dir: optional("KXED_BENCH_SHARED_DIR")?
                .map(|value| absolute("KXED_BENCH_SHARED_DIR", value))
                .transpose()?,
        };
        if let Some(shared) = &config.shared_dir {
            if !config
                .volumes
                .iter()
                .any(|volume| !volume.read_only && shared.starts_with(&volume.target))
            {
                return Err(format!(
                    "KXED_BENCH_SHARED_DIR {} must lie inside a writable KXED_BENCH_DOCKER_VOLUMES mount so every instance sees the same files",
                    shared.display()
                ));
            }
        }
        config.check_daemon()?;
        Ok(config)
    }

    /// 在任何容器启动前确认网络、子网与镜像，避免把配置错误拖成超时。
    fn check_daemon(&self) -> Result<(), String> {
        let subnets = registry::output(&[
            "network",
            "inspect",
            "--format",
            "{{range .IPAM.Config}}{{.Subnet}} {{end}}",
            &self.network,
        ])?;
        if !subnets
            .split_whitespace()
            .any(|subnet| parse_subnet(subnet).ok() == Some(self.subnet))
        {
            return Err(format!(
                "docker network {} does not declare subnet {}; found [{}]",
                self.network,
                self.subnet_text(),
                subnets.trim()
            ));
        }
        for image in std::iter::once(&self.image).chain(&self.netfilter_image) {
            registry::output(&["image", "inspect", "--format", "{{.Id}}", image])
                .map_err(|error| format!("image {image} is not available locally: {error}"))?;
        }
        Ok(())
    }

    pub(super) fn host(&self, index: usize) -> Result<Ipv4Addr, String> {
        let (network, prefix) = self.subnet;
        let offset = u32::try_from(index)
            .ok()
            .and_then(|index| index.checked_add(FIRST_HOST_OFFSET));
        let size = 1_u64 << (32 - prefix);
        match offset {
            Some(offset) if u64::from(offset) < size - 1 => Ok(Ipv4Addr::from(network + offset)),
            _ => Err(format!(
                "instance {index} does not fit in subnet {}",
                self.subnet_text()
            )),
        }
    }

    pub(super) fn cpuset(&self, index: usize) -> Result<String, String> {
        let first = index
            .checked_mul(self.cpus_per_node)
            .and_then(|offset| offset.checked_add(self.cpu_base))
            .ok_or("cpuset overflow")?;
        let last = first + self.cpus_per_node - 1;
        if let Some(online) = self.online_cpus.filter(|online| last >= *online) {
            return Err(format!(
                "instance {index} needs vCPU {first}-{last}, but only 0-{} are online; lower KXED_BENCH_DOCKER_CPU_BASE or KXED_BENCH_DOCKER_CPUS_PER_NODE",
                online - 1
            ));
        }
        Ok(if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        })
    }

    pub(super) fn shared_dir(&self) -> Result<&Path, String> {
        self.shared_dir.as_deref().ok_or_else(|| {
            "docker launcher requires KXED_BENCH_SHARED_DIR for files shared by the controller and instances".into()
        })
    }

    pub(super) fn cpus_per_node(&self) -> usize {
        self.cpus_per_node
    }

    pub(super) fn settings(&self) -> kxed::serde_json::Value {
        kxed::serde_json::json!({
            "image": self.image, "netfilter_image": self.netfilter_image, "network": self.network, "subnet": self.subnet_text(),
            "cpus_per_node": self.cpus_per_node, "cpu_base": self.cpu_base, "memory": self.memory,
            "binary_dir": self.binary_dir, "shared_dir": self.shared_dir, "pid_namespace": "host",
        })
    }

    pub(super) fn container(index: usize) -> String {
        format!("{RUN_PREFIX}-{index}")
    }

    pub(super) fn run_args(
        &self,
        index: usize,
        program: &Path,
        args: &[OsString],
        env: &[(String, OsString)],
        workdir: Option<&Path>,
    ) -> Result<Vec<OsString>, String> {
        let name = program
            .file_name()
            .ok_or_else(|| format!("program {} has no file name", program.display()))?;
        let mut out: Vec<OsString> = [
            "run",
            "--rm",
            "-i",
            "--init",
            "--pull",
            "never",
            "--pid=host",
        ]
        .map(OsString::from)
        .to_vec();
        for (flag, value) in [
            ("--name", Self::container(index)),
            ("--label", format!("{RUN_LABEL}={RUN_PREFIX}")),
            ("--network", self.network.clone()),
            ("--ip", self.host(index)?.to_string()),
            ("--cpuset-cpus", self.cpuset(index)?),
        ] {
            out.extend([flag.into(), value.into()]);
        }
        if let Some(memory) = &self.memory {
            out.extend(["--memory".into(), memory.into()]);
        }
        for volume in &self.volumes {
            let mode = if volume.read_only { ":ro" } else { "" };
            out.extend([
                "-v".into(),
                format!("{}:{}{mode}", volume.source, volume.target.display()).into(),
            ]);
        }
        if let Some(workdir) = workdir {
            out.extend(["-w".into(), workdir.as_os_str().to_owned()]);
        }
        for (key, value) in env {
            let value = value
                .to_str()
                .ok_or_else(|| format!("environment {key} is not UTF-8"))?;
            out.extend(["-e".into(), format!("{key}={value}").into()]);
        }
        out.push(self.image.clone().into());
        out.push(self.binary_dir.join(name).into_os_string());
        out.extend(args.iter().cloned());
        Ok(out)
    }

    fn subnet_text(&self) -> String {
        format!("{}/{}", Ipv4Addr::from(self.subnet.0), self.subnet.1)
    }
}
