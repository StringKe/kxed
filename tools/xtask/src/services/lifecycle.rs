use super::commands::{REDIS_CLUSTER_NODES, REDIS_SENTINEL_NODES, Step, docker};
use super::rounds::{Spec, Target};
use super::{
    FAKETIME_IMAGE, Kv, MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE, PG_FAKETIME_IMAGE,
    REDIS_FAKETIME_IMAGE, Sql, TIDB_FAKETIME_IMAGE,
};

const PG_CLUSTERS_STOP: &str = "compose --profile pg-clusters stop pg-cluster-a pg-cluster-b";

/// 轮次自己拉起的拓扑容器在轮次结束后停掉，无论成败；共享服务由 verify-all 统一停。
pub(super) fn teardown(name: &str, target: Target) -> Vec<Step> {
    match (name, target) {
        ("redis-cluster", _) => vec![docker(&format!(
            "compose --profile redis-cluster stop {REDIS_CLUSTER_NODES}"
        ))],
        ("redis-sentinel", _) => vec![docker(&format!(
            "compose --profile redis-sentinel stop {REDIS_SENTINEL_NODES}"
        ))],
        ("seaorm-replica", _) => vec![docker(
            "compose --profile replica stop pg-primary pg-replica",
        )],
        ("task-sql" | "auth" | "fly", Target::Sql(Sql::Pg)) => vec![docker(PG_CLUSTERS_STOP)],
        // 中断用例被 nextest 超时杀掉时 Drop 不执行，容器会停在 stopped；对运行中的容器 docker start 没有副作用。
        ("event-durable", Target::Sql(Sql::Pg)) => vec![docker("start kxed-test-pg")],
        ("event-durable", Target::Sql(Sql::Mysql)) => vec![docker("start kxed-test-mysql")],
        ("event-durable", Target::Sql(Sql::Tidb)) => vec![docker("start kxed-test-tidb")],
        ("event-durable", Target::Kv(Kv::Redis)) => vec![docker("start kxed-task-test-redis")],
        ("event-durable", Target::Kv(Kv::Valkey)) => vec![docker("start kxed-task-test-valkey")],
        _ => Vec::new(),
    }
}

/// 轮次用例按本地构建的镜像启动辅助容器；镜像缺失时用例会在中途失败，所以开跑前先核对。
pub(super) fn required_images(name: &str, target: Target) -> &'static [&'static str] {
    match (name, target) {
        // 墙钟用例按轮次后端起同种服务器的 faketime 镜像；security-shared 的 pg 目标连 compose 的共享 Redis。
        ("task-kv", Target::Kv(Kv::Redis)) => &[NETFILTER_IMAGE, REDIS_FAKETIME_IMAGE],
        ("task-kv", _) => &[NETFILTER_IMAGE, FAKETIME_IMAGE],
        ("task-sql-blackhole", _) => &[NETFILTER_IMAGE],
        ("redis", _) => &[NETFILTER_IMAGE],
        ("security-shared", Target::Kv(Kv::Valkey)) => &[FAKETIME_IMAGE],
        ("security-shared", _) => &[REDIS_FAKETIME_IMAGE],
        ("resident-sql", _) => &[NETFILTER_IMAGE],
        ("auth-sql-blackhole", _) => &[NETFILTER_IMAGE],
        ("task-sql-clock" | "task-sql" | "auth" | "fly", Target::Sql(Sql::Pg)) => {
            &[PG_FAKETIME_IMAGE]
        }
        ("task-sql-clock", Target::Sql(Sql::Mysql)) => &[MYSQL_FAKETIME_IMAGE],
        ("task-sql-clock", _) => &[TIDB_FAKETIME_IMAGE],
        _ => &[],
    }
}

/// 计划内全部轮次所需的本地镜像，按首次出现的顺序去重。
pub(super) fn planned_images(plan: &[(&'static Spec, Target)]) -> Vec<&'static str> {
    let mut images = Vec::new();
    for image in plan
        .iter()
        .flat_map(|(spec, target)| required_images(spec.name, *target))
    {
        if !images.contains(image) {
            images.push(*image);
        }
    }
    images
}
