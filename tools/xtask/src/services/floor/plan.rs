use super::super::commands::{steps, Step, SEARCH_ENGINES_TEST};
use super::backend::Backend;
use super::Floor;
use anyhow::Result;

/// 清掉 compose.yaml 写死的容器名与宿主端口，floor 的容器才不会与共享服务争名与争口。
pub(super) fn override_yaml(backend: &Backend) -> String {
    let spec = backend.spec();
    let mut out = String::from("services:\n");
    for service in spec.services {
        out.push_str(&format!("  {service}:\n    container_name: !reset null\n"));
        if service != &"tidb-init" {
            let (_, floor, inner) = spec.ports;
            out.push_str(&format!(
                "    ports: !override [\"127.0.0.1:{floor}:{inner}\"]\n"
            ));
        }
    }
    out
}

/// 轮次变量里该后端的连接串指向共享端口，换成 floor 专用端口。
pub(super) fn environment(
    backend: &Backend,
    env: Vec<(&'static str, String)>,
) -> Vec<(&'static str, String)> {
    let (shared, floor, _) = backend.spec().ports;
    env.into_iter()
        .map(|(key, value)| {
            let value = value.replace(
                &format!("127.0.0.1:{shared}"),
                &format!("127.0.0.1:{floor}"),
            );
            (key, value)
        })
        .collect()
}

impl Floor {
    /// 复用 `services rounds` 的命令，去掉拉起共享容器的 docker 步骤与要控制容器的用例批次。
    pub(super) fn steps(&self) -> Result<Vec<Step>> {
        let spec = self.backend.spec();
        let mut out = Vec::new();
        for round in self.rounds()? {
            match round {
                "search-engines" => out.push(engine_step(spec.filter)),
                "task-kv" => {
                    let [_, namespaced, _, control]: [Step; 4] = steps(round, spec.target)
                        .try_into()
                        .unwrap_or_else(|_| unreachable!("task-kv has four steps"));
                    out.extend([namespaced, control]);
                }
                _ => {
                    let cross_cluster = round == "task-sql" && self.backend == Backend::Pg;
                    out.extend(
                        steps(round, spec.target)
                            .into_iter()
                            .filter(|step| step.program != "docker")
                            .map(|step| {
                                if cross_cluster {
                                    without_cross_cluster(step)
                                } else {
                                    step
                                }
                            }),
                    );
                }
            }
        }
        Ok(out)
    }
}

/// 跨集群用例连的是 pg-clusters 的两台 faketime 集群，与被测 PostgreSQL 版本无关。
fn without_cross_cluster(mut step: Step) -> Step {
    if let Some(filter) = step.args.last_mut() {
        *filter = format!("({filter}) & !test(/^cross_cluster::/)");
    }
    step
}

/// `engine_outage` 按名字克隆共享容器再停它，floor 的容器不在共享项目里，这批用例与被测版本无关。
fn engine_step(filter: &str) -> Step {
    let command = format!(
        "{SEARCH_ENGINES_TEST} {filter} -- --include-ignored --skip shared_database_contract --skip shared_database_sync --skip sync_processes::relay_entry --skip engine_outage::"
    );
    Step {
        program: "cargo",
        args: command.split(' ').map(str::to_owned).collect(),
    }
}
