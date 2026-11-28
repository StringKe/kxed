//! 用例自起的一次性 Redis 或 Valkey 容器：换服务器配置或墙钟时不碰轮次的专用实例，Drop 时删除。

use kxed_core::testing::EVENT_LIMIT;
use std::process::Command;
use std::time::{Duration, Instant};

pub struct Server {
    pub name: String,
    pub url: String,
}

impl Server {
    /// 官方镜像的 entrypoint 把 `-` 开头的参数交给自带的 redis-server 或 valkey-server。
    pub fn start(image: &str, settings: &[&str]) -> Self {
        let name = format!("kxed-task-dedicated-{}", uuid::Uuid::new_v4().simple());
        let mut args = vec![
            "run",
            "-d",
            "--pull",
            "never",
            "--name",
            &name,
            "-p",
            "127.0.0.1::6379",
            image,
            "--save",
            "",
            "--appendonly",
            "no",
            "--protected-mode",
            "no",
        ];
        args.extend_from_slice(settings);
        docker(&args);
        let mut server = Self {
            url: String::new(),
            name,
        };
        let port = docker(&["port", &server.name, "6379/tcp"]);
        let address = port
            .lines()
            .next()
            .expect("published port")
            .trim()
            .to_owned();
        let deadline = Instant::now() + EVENT_LIMIT;
        while !server
            .cli(&["ping"])
            .is_ok_and(|reply| reply.starts_with("PONG"))
        {
            assert!(
                Instant::now() < deadline,
                "{} never answered PING",
                server.name
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        server.url = format!("redis://{address}/0");
        server
    }

    /// 在容器里用自带的命令行客户端执行一条命令，Valkey 镜像不保证带 redis-cli。
    pub fn cli(&self, args: &[&str]) -> Result<String, String> {
        let line = format!(
            "$(command -v valkey-cli || command -v redis-cli) {}",
            args.join(" ")
        );
        let output = Command::new("docker")
            .args(["exec", &self.name, "sh", "-c", &line])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.success() && !stdout.starts_with("ERR") {
            Ok(stdout)
        } else {
            Err(format!(
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    pub fn shell(&self, line: &str) {
        docker(&["exec", &self.name, "sh", "-c", line]);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .output();
    }
}

/// 轮次专用容器所用的镜像：用例按同一种服务器、同一个版本自起容器。
pub fn round_image() -> String {
    let container = std::env::var("KXED_TEST_TASK_REDIS_CONTAINER")
        .expect("KXED_TEST_TASK_REDIS_CONTAINER must name the dedicated Redis or Valkey container");
    docker(&["inspect", "--format", "{{.Config.Image}}", &container])
        .trim()
        .to_owned()
}

pub fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
