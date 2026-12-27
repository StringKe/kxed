use crate::kustomize::prepare;
use crate::support;
use anyhow::{Result, bail};
use std::process::Command;

pub const IMAGE: &str = "kxed-full-backend:local";
const READY_WINDOW: &str = "180s";

pub(crate) fn build_full_backend_image(tag: &str) -> Result<()> {
    support::run(
        Command::new("docker")
            .current_dir(support::workspace_root())
            .args([
                "build",
                "-f",
                "examples/full-backend/Dockerfile",
                "-t",
                tag,
                ".",
            ]),
    )
}

pub fn build_image() -> Result<()> {
    build_full_backend_image(IMAGE)
}

#[allow(unsafe_code)]
pub(crate) fn prepare_kind_cluster(
    label: &str,
    prefix: &str,
    cluster: &str,
) -> Result<tempfile::TempDir> {
    let kubeconfig = tempfile::Builder::new().prefix(prefix).tempdir()?;
    // 临时 kubeconfig 让 kind、kubectl 与 helm 都不改动用户默认 kubeconfig 的 current-context。
    // SAFETY: xtask 在单线程创建集群阶段设置 KUBECONFIG，无并发环境读写。
    unsafe {
        std::env::set_var("KUBECONFIG", kubeconfig.path().join("config"));
    }
    let clusters = support::output(Command::new("kind").args(["get", "clusters"]))?;
    if String::from_utf8_lossy(&clusters.stdout)
        .lines()
        .any(|line| line == cluster)
    {
        println!("{label}: removing leftover kind cluster {cluster}");
        delete_kind_cluster(label, cluster);
    }
    Ok(kubeconfig)
}

pub(crate) fn delete_kind_cluster(label: &str, name: &str) {
    match Command::new("kind")
        .args(["delete", "cluster", "--name", name])
        .status()
    {
        Ok(status) if status.success() => println!("{label}: kind cluster {name} deleted"),
        Ok(status) => eprintln!("FAIL: kind delete cluster --name {name} returned {status}"),
        Err(error) => eprintln!("FAIL: could not run kind delete cluster: {error}"),
    }
}

/// 集群名只属于本命令；存在即视为上次中断的残留，删掉重建。Drop 时删除集群，失败路径同样清理。
pub struct Kind {
    name: &'static str,
    pub context: String,
    _kubeconfig: tempfile::TempDir,
}

impl Kind {
    pub fn create(name: &'static str) -> Result<Self> {
        let kubeconfig = prepare_kind_cluster("k8s-runtime", "kxed-runtime-kube-", name)?;
        let kind = Self {
            name,
            context: format!("kind-{name}"),
            _kubeconfig: kubeconfig,
        };
        support::run(Command::new("kind").args([
            "create",
            "cluster",
            "--name",
            name,
            "--wait",
            READY_WINDOW,
        ]))?;
        Ok(kind)
    }

    pub fn kube(&self) -> Command {
        let mut command = Command::new("kubectl");
        command.args(["--context", &self.context]);
        command
    }

    pub fn helm(&self) -> Command {
        let mut command = Command::new("helm");
        command.args(["--kube-context", &self.context]);
        command
    }

    pub fn load_image(&self) -> Result<()> {
        support::run(Command::new("kind").args([
            "load",
            "docker-image",
            IMAGE,
            "--name",
            self.name,
        ]))
    }

    /// kind 节点在 docker 网络里的地址：controller 的 NodePort 与 L4 Service 的 NodePort 都从宿主直连它。
    pub fn node_address(&self) -> Result<String> {
        let output = support::output(Command::new("docker").args([
            "inspect",
            "--format",
            "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}",
            &format!("{}-control-plane", self.name),
        ]))?;
        let address = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if address.is_empty() {
            bail!(
                "kind node {}-control-plane has no docker network address",
                self.name
            );
        }
        Ok(address)
    }

    pub fn prepare_fixtures(&self) -> Result<()> {
        prepare::run(&self.context)
    }

    pub fn apply(&self, overlay: &str) -> Result<()> {
        support::run(
            self.kube()
                .args(["apply", "-k"])
                .arg(support::workspace_root().join(overlay)),
        )
    }

    pub fn rollout(&self, resource: &str) -> Result<()> {
        support::run(self.kube().args([
            "-n",
            "kxed",
            "rollout",
            "status",
            resource,
            "--timeout=180s",
        ]))
    }

    /// 前台级联删除旧 workload，旧 Pod 全部退出后新 overlay 的 Service 才不会同时选中两代 Pod。
    pub fn replace_workloads(&self, resources: &[&str]) -> Result<()> {
        support::run(
            self.kube()
                .args(["-n", "kxed", "delete"])
                .args(resources)
                .args(["--ignore-not-found", "--cascade=foreground", "--wait=true"]),
        )
    }

    pub fn script(&self, script: &str, label_check: bool) -> Result<()> {
        let mut command = Command::new("bash");
        command
            .current_dir(support::workspace_root())
            .arg(script)
            .env("KXED_TEST_DEPLOY_RUNTIME_CONTEXT", &self.context);
        if label_check {
            command.env("KXED_TEST_DEPLOY_LABEL_CHECK", "1");
        }
        support::run(&mut command)
    }

    pub fn diagnostics(&self, controller_namespace: &str) {
        for args in [
            &[
                "-n",
                "kxed",
                "get",
                "pod,service,endpointslice,ingress,gateway,httproute",
                "-o",
                "wide",
            ][..],
            &["-n", "kxed", "get", "events", "--sort-by=.lastTimestamp"][..],
            &[
                "-n",
                controller_namespace,
                "get",
                "pod,service",
                "-o",
                "wide",
            ][..],
            &[
                "-n",
                controller_namespace,
                "logs",
                "--all-containers",
                "--prefix",
                "--tail=60",
                "-l",
                "app.kubernetes.io/name",
            ][..],
        ] {
            let _ = self.kube().args(args).status();
        }
    }
}

impl Drop for Kind {
    fn drop(&mut self) {
        delete_kind_cluster("k8s-runtime", self.name);
    }
}
