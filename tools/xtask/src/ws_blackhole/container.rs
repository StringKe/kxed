use crate::support::{self, ports::Ports, registry};
use anyhow::{Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::process::{Command, Stdio};
use std::time::Duration;

const NETFILTER: &str = "kxed-test-netfilter:local";
const BINARY: &str = "/target/debug/kxed-example-full-backend";
const TARGET: &str = "kxed-fly-cluster-target:/target";
const CARGO: &str = "kxed-fly-cluster-cargo:/cargo";

pub(super) struct Placement {
    name: String,
    network: String,
    image: String,
    pub http: u16,
    pub ws: u16,
    pub management: u16,
}

impl Placement {
    pub fn create() -> Result<Self> {
        support::require_images(&[(NETFILTER, "docker compose --profile tools build netfilter")])?;
        let name = format!("kxed-ws-blackhole-{}", support::random_hex(4)?);
        let mut ports = Ports::new()?;
        let placement = Self {
            network: format!("{name}-net"),
            name,
            image: std::env::var("KXED_WS_BLACKHOLE_RUST_IMAGE")
                .unwrap_or_else(|_| registry::hub_image("rust:1.98.1-bookworm")),
            http: ports.tcp()?,
            ws: ports.tcp()?,
            management: ports.tcp()?,
        };
        support::run(Command::new("docker").args(["network", "create", &placement.network]))?;
        Ok(placement)
    }

    pub fn build(&self) -> Result<()> {
        let source = format!("{}:/src:ro", support::workspace_root().display());
        support::run(Command::new("docker").args([
            "run",
            "--rm",
            "--name",
            &format!("{}-build", self.name),
            "-v",
            &source,
            "-v",
            TARGET,
            "-v",
            CARGO,
            "-w",
            "/src",
            "-e",
            "CARGO_TARGET_DIR=/target",
            "-e",
            "CARGO_HOME=/cargo",
            &self.image,
            "cargo",
            "build",
            "--locked",
            "-p",
            "kxed-example-full-backend",
        ]))
    }

    pub fn launch(&self, read_idle: Duration, secret: &str) -> Result<()> {
        let source = format!("{}:/src:ro", support::workspace_root().display());
        let mut command = Command::new("docker");
        command.args([
            "run",
            "-d",
            "--name",
            &self.name,
            "--network",
            &self.network,
            "-v",
            &source,
            "-v",
            &format!("{TARGET}:ro"),
            "-w",
            "/tmp",
            "-p",
            &format!("127.0.0.1:{}:8080", self.http),
            "-p",
            &format!("127.0.0.1:{}:8081", self.ws),
            "-p",
            &format!("127.0.0.1:{}:9090", self.management),
        ]);
        let env = [
            ("KXED_ENV", "production".to_owned()),
            (
                "KXED_CONFIG_DIR",
                "/src/examples/full-backend/config".to_owned(),
            ),
            ("KXED__SERVER__HTTP__BIND", "0.0.0.0:8080".to_owned()),
            ("KXED__SERVER__CONNECTIONS__MAX", "1".to_owned()),
            ("KXED__SERVER__WEBSOCKET__BIND", "0.0.0.0:8081".to_owned()),
            (
                "KXED__SERVER__WEBSOCKET__READ_IDLE_TIMEOUT",
                format!("{}s", read_idle.as_secs()),
            ),
            ("KXED__SERVER__MANAGEMENT__BIND", "0.0.0.0:9090".to_owned()),
            ("KXED__SECURITY__TRUSTED_PROXY__POLICY", "peer".to_owned()),
            (
                "KXED__SECURITY__RATE_LIMIT__REQUESTS_PER_SECOND",
                "1000".to_owned(),
            ),
            ("KXED__SECURITY__RATE_LIMIT__BURST", "1000".to_owned()),
            (
                "KXED__APP__KEY",
                STANDARD.encode(support::random_hex(32)?.as_bytes()),
            ),
            ("KXED__AUTH__JWT__SECRET", secret.to_owned()),
        ];
        for (key, value) in &env {
            command.args(["-e", key]);
            command.env(key, value);
        }
        command.args([&self.image, BINARY]);
        support::run(&mut command)
    }

    pub fn filter(&self, blocked: bool) -> Result<()> {
        let action = if blocked { "-I" } else { "-D" };
        for (chain, side) in [("INPUT", "--dport"), ("OUTPUT", "--sport")] {
            support::run(Command::new("docker").args([
                "run",
                "--rm",
                "--pull",
                "never",
                "--cap-add",
                "NET_ADMIN",
                "--network",
                &format!("container:{}", self.name),
                NETFILTER,
                "iptables",
                action,
                chain,
                "-p",
                "tcp",
                side,
                "8081",
                "-j",
                "DROP",
            ]))?;
        }
        Ok(())
    }

    pub fn dropped(&self) -> Result<u64> {
        let output = support::output(Command::new("docker").args([
            "run",
            "--rm",
            "--pull",
            "never",
            "--cap-add",
            "NET_ADMIN",
            "--network",
            &format!("container:{}", self.name),
            NETFILTER,
            "iptables-save",
            "-c",
        ]))?;
        let text = String::from_utf8(output.stdout)?;
        let mut dropped = 0;
        for line in text
            .lines()
            .filter(|line| line.contains("-j DROP") && line.contains("8081"))
        {
            let packets: u64 = line
                .trim_start_matches('[')
                .split(':')
                .next()
                .context("missing DROP packet count")?
                .parse()?;
            dropped += packets;
        }
        println!("WS DROP counters:\n{text}");
        Ok(dropped)
    }

    pub fn remove_app(&self) -> Result<()> {
        support::run(Command::new("docker").args(["container", "remove", "-f", &self.name]))
    }

    pub fn logs(&self) {
        let _ = Command::new("docker")
            .args(["logs", "--tail", "100", &self.name])
            .status();
    }
}

impl Drop for Placement {
    fn drop(&mut self) {
        for name in [&self.name, &format!("{}-build", self.name)] {
            let _ = Command::new("docker")
                .args(["container", "remove", "-f", name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let status = Command::new("docker")
            .args(["network", "remove", &self.network])
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("could not remove network {}", self.network);
        }
    }
}
