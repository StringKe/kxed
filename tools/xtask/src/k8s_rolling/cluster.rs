use super::{APP_SELECTOR, CLUSTER, CONTEXT, IMAGE, NAMESPACE, NODE_PORT};
use crate::kustomize::fixtures;
use crate::shutdown_load::load::{exchange, Outcome};
use crate::support::{self, jwt::Signer};
use anyhow::{bail, ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::json;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const READY_WINDOW: Duration = Duration::from_secs(180);

pub fn kube() -> Command {
    let mut command = Command::new("kubectl");
    command.args(["--context", CONTEXT, "-n", NAMESPACE]);
    command
}

pub fn build_image() -> Result<()> {
    let root = support::workspace_root();
    support::run(Command::new("docker").current_dir(&root).args([
        "build",
        "-f",
        "examples/full-backend/Dockerfile",
        "-t",
        IMAGE,
        ".",
    ]))
}

/// 集群名只属于本命令；存在即视为上次中断的残留，删掉重建。Drop 时删除集群，失败路径同样清理。
pub struct Kind {
    _kubeconfig: tempfile::TempDir,
}

impl Kind {
    pub fn create(host_port: u16) -> Result<Self> {
        let kubeconfig = tempfile::Builder::new()
            .prefix("kxed-rolling-kube-")
            .tempdir()?;
        // 临时 kubeconfig 让 kind 与 kubectl 不改动用户默认 kubeconfig 的 current-context。
        std::env::set_var("KUBECONFIG", kubeconfig.path().join("config"));
        let clusters = support::output(Command::new("kind").args(["get", "clusters"]))?;
        if String::from_utf8_lossy(&clusters.stdout)
            .lines()
            .any(|name| name == CLUSTER)
        {
            println!("k8s-rolling: removing leftover kind cluster {CLUSTER}");
            delete_cluster();
        }
        let mut config = tempfile::NamedTempFile::new()?;
        write!(
            config,
            "kind: Cluster\napiVersion: kind.x-k8s.io/v1alpha4\nnodes:\n  - role: control-plane\n    extraPortMappings:\n      - containerPort: {NODE_PORT}\n        hostPort: {host_port}\n        listenAddress: 127.0.0.1\n        protocol: TCP\n"
        )?;
        config.flush()?;
        let kind = Self {
            _kubeconfig: kubeconfig,
        };
        support::run(
            Command::new("kind")
                .args([
                    "create", "cluster", "--name", CLUSTER, "--wait", "180s", "--config",
                ])
                .arg(config.path()),
        )?;
        Ok(kind)
    }

    pub fn deploy(&self) -> Result<()> {
        support::run(Command::new("kind").args([
            "load",
            "docker-image",
            IMAGE,
            "--name",
            CLUSTER,
        ]))?;
        fixtures::prepare(CONTEXT)?;
        let root = support::workspace_root();
        support::run(
            Command::new("kubectl")
                .args(["--context", CONTEXT, "apply", "-k"])
                .arg(root.join("deploy/k8s/app")),
        )?;
        create_node_port_service()?;
        support::run(kube().args(["rollout", "status", "deployment/kxed", "--timeout=300s"]))
    }
}

impl Drop for Kind {
    fn drop(&mut self) {
        delete_cluster();
    }
}

fn delete_cluster() {
    let status = Command::new("kind")
        .args(["delete", "cluster", "--name", CLUSTER])
        .status();
    match status {
        Ok(status) if status.success() => println!("k8s-rolling: kind cluster {CLUSTER} deleted"),
        Ok(status) => eprintln!("FAIL: kind delete cluster --name {CLUSTER} returned {status}"),
        Err(error) => eprintln!("FAIL: could not run kind delete cluster: {error}"),
    }
}

/// 与 `kxed-http` 同 selector 的 NodePort：宿主请求经 kind 端口映射进入节点，再由 kube-proxy 按连接选 endpoint。
fn create_node_port_service() -> Result<()> {
    let manifest = json!({"apiVersion": "v1", "kind": "Service",
        "metadata": {"name": super::SERVICE, "namespace": NAMESPACE},
        "spec": {"type": "NodePort",
            "selector": {"app.kubernetes.io/name": "kxed-full-backend", "app.kubernetes.io/component": "app"},
            "ports": [{"name": "http", "port": 8080, "targetPort": "http", "protocol": "TCP", "nodePort": NODE_PORT}]}});
    let mut file = tempfile::NamedTempFile::new()?;
    serde_json::to_writer(&mut file, &manifest)?;
    file.flush()?;
    support::run(kube().args(["create", "-f"]).arg(file.path()))
}

pub fn app_pods() -> Result<Vec<String>> {
    let output = support::output(kube().args([
        "get",
        "pod",
        "-l",
        APP_SELECTOR,
        "-o",
        "jsonpath={range .items[*]}{.metadata.name}{\"\\n\"}{end}",
    ]))?;
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// 全部副本 ready 后，再要求经 NodePort 连续 20 次 `GET /` 都是 200，确认宿主到 Service 的数据面已通。
pub fn wait_serving(host_port: u16, replicas: usize) -> Result<Vec<String>> {
    let deadline = Instant::now() + READY_WINDOW;
    let mut streak = 0;
    while Instant::now() < deadline {
        let pods = app_pods()?;
        let ok = exchange(host_port, "GET", "/plugins", None).outcome == Outcome::Status(200);
        streak = if ok && pods.len() == replicas {
            streak + 1
        } else {
            0
        };
        if streak >= 20 {
            return Ok(pods);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("{replicas} app Pods did not serve GET / through NodePort {host_port} within {READY_WINDOW:?}")
}

/// 受保护路由只认 `kxed-resources` 里 access.toml 的签名密钥；密钥只在内存里使用，不打印。
pub fn signer() -> Result<Signer> {
    let output = kube()
        .args([
            "get",
            "secret",
            "kxed-resources",
            "-o",
            "jsonpath={.data.access\\.toml}",
        ])
        .stderr(Stdio::null())
        .output()?;
    if !output.status.success() {
        bail!("could not read kxed-resources access.toml");
    }
    let text = String::from_utf8(STANDARD.decode(output.stdout.trim_ascii())?)?;
    let key = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("jwt_key_base64"))
        .and_then(|rest| rest.trim().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"'))
        .context("kxed-resources access.toml lacks jwt_key_base64")?;
    Signer::from_base64(key)
}

pub fn lifecycle() -> Result<(i64, i64)> {
    let output = support::output(kube().args(["get", "deployment", "kxed", "-o", "json"]))?;
    let deployment: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let pod = &deployment["spec"]["template"]["spec"];
    let grace = pod["terminationGracePeriodSeconds"]
        .as_i64()
        .context("Deployment lacks terminationGracePeriodSeconds")?;
    let command = &pod["containers"][0]["lifecycle"]["preStop"]["exec"]["command"];
    let pre_stop = (command[0] == "/bin/sleep")
        .then(|| {
            command[1]
                .as_str()
                .and_then(|value| value.parse::<i64>().ok())
        })
        .flatten()
        .context("Deployment preStop is not `/bin/sleep <seconds>`")?;
    Ok((pre_stop, grace))
}

pub fn prestop_events() -> Result<()> {
    let failed = support::output(kube().args([
        "get",
        "events",
        "--field-selector",
        "reason=FailedPreStopHook",
        "-o",
        "name",
    ]))?;
    ensure!(
        failed.stdout.trim_ascii().is_empty(),
        "kubelet reported FailedPreStopHook events"
    );
    support::run(kube().args([
        "get",
        "events",
        "--field-selector",
        "reason=Killing",
        "--sort-by=.lastTimestamp",
        "-o",
        "custom-columns=TIME:.lastTimestamp,POD:.involvedObject.name,MESSAGE:.message",
    ]))
}

pub fn diagnostics() {
    for args in [
        &["get", "pod,endpointslice", "-o", "wide"][..],
        &["get", "events", "--sort-by=.lastTimestamp"][..],
    ] {
        let _ = kube().args(args).status();
    }
    let _ = kube()
        .args(["logs", "-l", APP_SELECTOR, "--tail=60", "--prefix"])
        .status();
}
