use super::rounds::{Spec, Target};
use super::{
    FAKETIME_IMAGE, Kv, MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE, PG_FAKETIME_IMAGE,
    REDIS_FAKETIME_IMAGE, SEARCH_ENGINES, Sql, TIDB_FAKETIME_IMAGE,
};

/// 冻结、墙钟跳变与黑洞回池用例各自起停或暂停数据库容器，单独成轮；lib 里只有这几组用例读真实库变量。
const TASK_SQL_FILTER: &str = "(binary(task_storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) | (kind(lib) & test(/^task::storage::sql::transaction::tests::/))";
const TASK_SQL_NEXTEST: &str = "nextest run --profile sql --locked -p kxed-runtime --all-features --run-ignored all --lib --test task_storage_sql -E";
const STORAGE_SQL_NEXTEST: &str = "nextest run --profile sql --locked -p kxed-runtime --all-features --run-ignored all --test task_storage_sql -E";
/// 只适用于部分后端的用例在其他后端上 panic，各轮按后端把它们排除，不靠打印 SKIP 计为通过。
const SQLITE_ONLY: &str = "test(/::sqlite_/)";
/// 这条 activation 用例在 SQLite 与 PostgreSQL 上都成立，不加后端前缀，按全名排除。
const PG_ONLY: &str = "test(/^concurrent_index::/) | test(/::postgres_/) | test(=activation::owned_and_injected_stores_start_when_the_health_scan_outlasts_the_control_timeout)";
const MYSQL_PROTOCOL_ONLY: &str = "test(/::mysql_/)";
/// MySQL 的接纳与结算走 group commit，不经逐项提交的接纳许可与放弃续跑。
const NOT_GROUPED: &str = "test(=task::storage::sql::transaction::tests::admission::an_admission_abandoned_inside_its_transaction_returns_the_admission_permit) | test(=task::storage::sql::transaction::tests::settlement::an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe)";
/// TiDB 走 MySQL 协议但逐项提交，只在 MySQL group commit 下成立的放弃用例不在 TiDB 上跑。
const NOT_TIDB: &str = "test(=task::storage::sql::transaction::tests::session::statements_outside_transactions_carry_session_wait_limits) | test(/^group_commit::abandoned::mysql_/)";
const TASK_KV_COMPOSE: &str = "compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey";
pub(super) const TASK_KV_TEST: &str = "test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry";
/// 这些模块暂停、杀掉、重启或黑洞轮次的专用容器，合计约占整套串行耗时的一半。
pub(super) const TASK_KV_CONTAINER_FAULTS: [&str; 5] = [
    "paused::",
    "reply_pairing::",
    "blackhole::",
    "late_writes::",
    "persistence::",
];
const TASK_KV_CONTROL_TEST: &str = "test --locked -p kxed-smoke --features task-redis --test cli control::redis_ -- --ignored --test-threads=1";
const REDIS_CLUSTER_NODES: &str = "redis-cluster-net redis-cluster-1 redis-cluster-2 redis-cluster-3 redis-cluster-4 redis-cluster-5 redis-cluster-6";
const REDIS_SENTINEL_NODES: &str = "redis-sentinel-net redis-sentinel-master redis-sentinel-replica redis-sentinel-1 redis-sentinel-2 redis-sentinel-3";
const REDIS_TOPOLOGY_TEST: &str = "test --locked -p kxed-plugins --features redis-sentinel,redis-tls,redis-tls-ring,redis-replicas,redis-unix-sockets --test redis_topology -- --ignored --test-threads=1 --nocapture";
/// sentinel URL 带 `sentinelPassword`，缺 `redis-sentinel` 时 boot 拒绝；cluster 轮次用同一条命令。
const CACHE_TOPOLOGY_TEST: &str = "test --locked -p kxed-plugins --features cache-redis,redis-sentinel --test cache_topology -- --ignored --test-threads=1 --nocapture";
const SECURITY_TOPOLOGY_TEST: &str = "test --locked -p kxed-plugins --features security-redis,redis-sentinel --test security_topology -- --ignored --test-threads=1 --nocapture";
/// session 的拓扑用例只有 cluster 一组；`session` 轮次只跑 lib 与黑洞用例，因此不混入它们。
const SESSION_TOPOLOGY_TEST: &str = "test --locked -p kxed-plugins --features session-redis --test session_topology -- --ignored --test-threads=1 --nocapture";
/// `use_log` 是每进程只能设置一次的 `OnceLock`，这组用例必须一进程一用例，所以用 nextest 而不是 `cargo test`。
const EVENT_DURABLE_NEXTEST: &str =
    "nextest run --locked -p kxed --all-features --run-ignored only --test durable_event -E";
/// `Cache::once` 在共享 Redis cache 上的失败撤销与崩溃标记过期，用例在 facade 的 integration binary 里。
const WEBHOOK_REPLAY_NEXTEST: &str = "nextest run --locked -p kxed --all-features --run-ignored only --test integration -E test(/^webhook_replay::/)";
/// 命令单实例经共享 Redis 互斥：测试可执行文件按角色重跑自己，起两个命令进程竞争同一把锁。
const CLI_EXCLUSIVE_REDIS_TEST: &str =
    "test --locked -p kxed --all-features --test cli_exclusive_redis -- --ignored --test-threads=1";
const TASK_KV_UP: &str = "compose --profile task up --detach --wait task-redis task-valkey";
const REDIS_REAL_SERVER_TEST: &str = "test --locked -p kxed-plugins --features redis,redis-tls,redis-tls-ring,redis-sentinel,redis-replicas,redis-unix-sockets --test redis_real_server -- --ignored";
const REDIS_BLACKHOLE_CASE: &str =
    "blackholed_connections_to_a_real_server_are_replaced_and_readiness_recovers";
const SECURITY_SHARED_TEST: &str = "test --locked -p kxed-plugins --features security-redis --lib -- --ignored shared processes_share_one_handler_counter_in_redis";
const AUTH_LIB_TEST: &str = "test --locked -p kxed-plugins --features auth-session,auth-sqlite,auth-postgres,auth-mysql,security-redis --lib auth:: -- --ignored";
pub(super) const SEARCH_ENGINES_TEST: &str = "test --locked -p kxed-plugins --features analytics-clickhouse,analytics-lake,search-elasticsearch,search-opensearch,search-meilisearch,search-typesense,seaorm-sqlite,seaorm-postgres,seaorm-mysql --test search_integration";
/// 主从只在匿名卷里，每轮重建拿到刚做完基础备份的副本。
const SEAORM_REPLICA_COMPOSE: &str = "compose --profile replica up --detach --wait --force-recreate --renew-anon-volumes pg-primary pg-replica";
/// `postgres_` 用例比对两台刚 initdb 的集群，表 OID 相同要求两边从同一个初始状态按同样顺序建表，所以每轮重建。
const PG_CLUSTERS_COMPOSE: &str = "compose --profile pg-clusters up --detach --wait --force-recreate --renew-anon-volumes pg-cluster-a pg-cluster-b";
const PG_CLUSTERS_STOP: &str = "compose --profile pg-clusters stop pg-cluster-a pg-cluster-b";

#[derive(Debug, PartialEq)]
pub(super) struct Step {
    pub(super) program: &'static str,
    pub(super) args: Vec<String>,
}

fn step(program: &'static str, args: &str) -> Step {
    Step {
        program,
        args: args.split(' ').map(str::to_owned).collect(),
    }
}

fn cargo(args: &str) -> Step {
    step("cargo", args)
}

/// 用例连不上引擎时只报连接失败，看不出缺的是哪个容器；轮次先拉起并等健康检查通过，已在运行的不受影响。
fn search_engines_up() -> Step {
    step(
        "docker",
        &format!(
            "compose --profile search up --detach --wait {}",
            SEARCH_ENGINES.join(" ")
        ),
    )
}

/// 整套串行跑一遍在负载下接近单条命令 10 分钟的上限，分两批：第一批不暂停、杀掉、重启或黑洞轮次的专用容器，第二批只跑这些容器故障用例。
fn task_kv_batches() -> [Step; 2] {
    let mut namespaced = cargo(TASK_KV_TEST);
    let mut faults = cargo(TASK_KV_TEST);
    for module in TASK_KV_CONTAINER_FAULTS {
        namespaced
            .args
            .extend(["--skip".to_owned(), module.to_owned()]);
        faults.args.push(module.to_owned());
    }
    [namespaced, faults]
}

fn event_durable(filter: &str) -> Step {
    let mut step = cargo(EVENT_DURABLE_NEXTEST);
    step.args.push(filter.to_owned());
    step
}

/// 命令与各 crate README、`CONTRIBUTING.md` 的轮次说明一致；ignored 用例只在这里被跑到。
pub(super) fn steps(name: &str, target: Target) -> Vec<Step> {
    match (name, target) {
        ("task-sql", Target::Sql(sql)) => {
            let mut step = cargo(TASK_SQL_NEXTEST);
            step.args.push(task_sql_filter(sql));
            match sql {
                Sql::Pg => vec![self::step("docker", PG_CLUSTERS_COMPOSE), step],
                _ => vec![step],
            }
        }
        ("task-sql-pause", _) => vec![cargo(
            "test --locked -p kxed-runtime --all-features --test task_storage_sql paused:: -- --include-ignored",
        )],
        // 用例按引擎自起 libfaketime 库容器，不读轮次的共享库；只跑与本轮后端同引擎的一组。
        ("task-sql-clock", Target::Sql(sql)) => {
            let engine = match sql {
                Sql::Pg => "postgres",
                Sql::Mysql => "mysql",
                Sql::Tidb => "tidb",
            };
            let mut step = cargo(STORAGE_SQL_NEXTEST);
            step.args.push(format!(
                "binary(task_storage_sql) & test(/^server_clock::{engine}::/)"
            ));
            vec![step]
        }
        // 用例按轮次库容器的镜像自起专用库再加 iptables 黑洞。
        ("task-sql-blackhole", _) => {
            let mut step = cargo(STORAGE_SQL_NEXTEST);
            step.args
                .push("binary(task_storage_sql) & test(/^faults::blackholed::/)".into());
            vec![step]
        }
        // 用例按轮次库容器的镜像自起专用库，再停机、冻结或加 iptables 黑洞，不碰轮次共享库；同一进程同一时刻只跑一个 App。
        ("resident-sql", _) => vec![cargo(
            "test --locked -p kxed-example-resident-sql -- --ignored --test-threads=1",
        )],
        // 只开所测后端的 feature，不用 --all-features：session 的 SQL store 按 feature 选驱动。
        ("session-sql", Target::Sql(sql)) => {
            let feature = if sql == Sql::Pg {
                "session-sql,seaorm-postgres"
            } else {
                "session-sql,seaorm-mysql"
            };
            vec![cargo(&format!(
                "test --locked -p kxed-plugins --features {feature} --test session_sql_shared -- --ignored"
            ))]
        }
        ("upload-s3", _) => vec![
            step(
                "docker",
                "compose --profile storage up --detach --wait rustfs",
            ),
            step("docker", "compose --profile storage run --rm rustfs-init"),
            cargo(
                "test --locked -p kxed-plugins --features object-store-multipart,object-store-s3 --test object_store_s3 -- --ignored",
            ),
            cargo(
                "test --locked -p kxed-plugins --features livecell-object-store,object-store-s3 --test livecell_upload_s3 -- --ignored",
            ),
        ],
        // 套件会 SIGKILL、pause 和重启容器，每轮重建拿到干净的专用实例；之后两个服务进程经命令行共用同一实例的队列控制。
        ("task-kv", _) => {
            let [namespaced, faults] = task_kv_batches();
            vec![
                step("docker", TASK_KV_COMPOSE),
                namespaced,
                faults,
                cargo(TASK_KV_CONTROL_TEST),
            ]
        }
        ("seaorm", Target::Sql(sql)) => {
            // 只开所测后端的 SQL 驱动，避免 PostgreSQL 专属用例拿 MySQL URL 运行；轮转代理用例另起两台 MySQL，只在 mysql 轮次运行。
            let (features, proxy) = match sql {
                Sql::Pg => ("--features seaorm-postgres,seaorm-migration,testing", ""),
                Sql::Mysql => (
                    "--features seaorm-mysql,seaorm-migration,testing",
                    " --test seaorm_proxy_topology",
                ),
                Sql::Tidb => ("--features seaorm-mysql,seaorm-migration,testing", ""),
            };
            vec![cargo(&format!(
                "test --locked -p kxed-plugins {features} --lib --test seaorm_audit --test seaorm_tenant{proxy} -- --ignored --skip migration_process::holder_entry"
            ))]
        }
        ("seaorm-replica", _) => vec![
            step("docker", SEAORM_REPLICA_COMPOSE),
            cargo(
                "test --locked -p kxed-plugins --features seaorm-postgres --test seaorm_read_replica -- --ignored",
            ),
        ],
        ("auth-sql-pause", _) => vec![cargo(
            "test --locked -p kxed-plugins --features auth-sqlite,auth-postgres,auth-mysql --test auth_outage_sql paused:: -- --ignored",
        )],
        ("auth-sql-blackhole", _) => vec![cargo(
            "test --locked -p kxed-plugins --features auth-sqlite,auth-postgres,auth-mysql --test auth_outage_sql blackholed:: -- --ignored",
        )],
        // `postgres_` 用例连 pg-clusters 的两台集群，不读轮次的共享库，只在 pg 轮次运行。
        ("auth", Target::Sql(Sql::Pg)) => {
            vec![step("docker", PG_CLUSTERS_COMPOSE), cargo(AUTH_LIB_TEST)]
        }
        ("auth", _) => vec![cargo(&format!("{AUTH_LIB_TEST} --skip postgres_"))],
        ("fly", Target::Sql(Sql::Pg)) => vec![
            step("docker", PG_CLUSTERS_COMPOSE),
            cargo(
                "test --locked -p kxed-livecell --features fly-sqlite,fly-postgres,fly-mysql --lib fly::seaorm::tests:: -- --ignored",
            ),
        ],
        ("fly", _) => vec![cargo(
            "test --locked -p kxed-livecell --features fly-sqlite,fly-postgres,fly-mysql --lib fly::seaorm::tests:: -- --ignored --skip postgres_",
        )],
        ("search-db", Target::Sql(sql)) => {
            let mut steps = vec![cargo(&format!(
                "{SEARCH_ENGINES_TEST} shared_database_contract -- --ignored"
            ))];
            let fts = match sql {
                Sql::Pg => None,
                Sql::Mysql => Some("full_text_hits_rank_and_bind_through_fts_match_word"),
                Sql::Tidb => Some("tidb_without_full_text_falls_back_to_like"),
            };
            if let Some(test) = fts {
                steps.push(cargo(&format!("test --locked -p kxed-plugins --features search,seaorm-mysql --lib search::database::tidb_fts::tests::{test} -- --ignored --exact")));
            }
            steps
        }
        // TiDB 不支持触发器，跳过靠触发器制造存储错误的场景；pg 与 mysql 按子串匹配连带运行它。
        ("search-sync", Target::Sql(Sql::Tidb)) => vec![cargo(&format!(
            "{SEARCH_ENGINES_TEST} shared_database_sync -- --ignored --skip shared_database_sync_triggers"
        ))],
        ("search-sync", _) => vec![cargo(&format!(
            "{SEARCH_ENGINES_TEST} shared_database_sync -- --ignored"
        ))],
        ("notify", _) => vec![cargo(
            "test --locked -p kxed-plugins --features notify-http,seaorm-sqlite,seaorm-postgres,seaorm-mysql,testing --test notify_integration shared_database_contract -- --ignored",
        )],
        ("features", _) => vec![cargo(
            "test --locked -p kxed-plugins --features settings,seaorm-sqlite,seaorm-postgres,seaorm-mysql --test features_integration shared_database_contract -- --ignored",
        )],
        ("settings", _) => vec![cargo(
            "test --locked -p kxed-plugins --features settings-fly,seaorm-sqlite,seaorm-postgres,seaorm-mysql --test settings_integration shared_database_contract -- --ignored",
        )],
        // lib 里有读同一变量的 ignored 用例（显式 backend = redis 时用共享后端），与 integration binary 一起跑。
        ("cache", _) => vec![
            step("docker", TASK_KV_UP),
            cargo(WEBHOOK_REPLAY_NEXTEST),
            cargo(CLI_EXCLUSIVE_REDIS_TEST),
            cargo(
                "test --locked -p kxed-plugins --features cache-redis --lib --test cache_redis -- --include-ignored --test-threads=1",
            ),
        ],
        // 轮次同时设置 SQL 与 Redis 变量，按用例名选族；中断用例停掉轮次存储容器，单独一步串行跑。
        ("event-durable", Target::Sql(_)) => vec![
            event_durable("test(/^durable_event::backends::sql::/) & !test(/::outage_/)"),
            event_durable("test(/^durable_event::backends::sql::outage_/)"),
        ],
        ("event-durable", Target::Kv(_)) => vec![
            step("docker", TASK_KV_UP),
            event_durable("test(/^durable_event::backends::redis::/) & !test(/::outage_/)"),
            event_durable("test(/^durable_event::backends::redis::outage_/)"),
        ],
        ("session", _) => vec![cargo(
            "test --locked -p kxed-plugins --features session-redis --lib --test session_redis_blackhole -- --ignored",
        )],
        // 黑洞丢掉 task-redis 或 task-valkey 的全部外部 TCP，valkey 目标下其余用例也连这个容器，所以黑洞用例单独一步。
        ("redis", _) => vec![
            step("docker", TASK_KV_UP),
            cargo(&format!(
                "{REDIS_REAL_SERVER_TEST} --skip {REDIS_BLACKHOLE_CASE}"
            )),
            cargo(&format!(
                "{REDIS_REAL_SERVER_TEST} --exact {REDIS_BLACKHOLE_CASE}"
            )),
        ],
        ("security-shared", Target::Kv(_)) => {
            vec![step("docker", TASK_KV_UP), cargo(SECURITY_SHARED_TEST)]
        }
        ("security-shared", _) => vec![cargo(SECURITY_SHARED_TEST)],
        ("plugin-stack", _) => vec![cargo(
            "test --locked -p kxed-example-plugin-stack --test integration notes_schema -- --include-ignored",
        )],
        // 故障转移用例会 kill 节点，每轮重建拿到干净的拓扑；cluster 的 nodes.conf 在匿名卷里，必须随之丢弃。
        ("redis-cluster", _) => vec![
            step(
                "docker",
                &format!(
                    "compose --profile redis-cluster up --detach --wait --force-recreate --renew-anon-volumes {REDIS_CLUSTER_NODES}"
                ),
            ),
            step(
                "docker",
                "compose --profile redis-cluster run --rm redis-cluster-init",
            ),
            cargo(&format!("{REDIS_TOPOLOGY_TEST} cluster::")),
            cargo(&format!("{CACHE_TOPOLOGY_TEST} cluster::")),
            cargo(&format!("{SECURITY_TOPOLOGY_TEST} cluster::")),
            cargo(&format!("{SESSION_TOPOLOGY_TEST} cluster::")),
        ],
        ("redis-sentinel", _) => vec![
            step(
                "docker",
                &format!(
                    "compose --profile redis-sentinel up --detach --wait --force-recreate --renew-anon-volumes {REDIS_SENTINEL_NODES}"
                ),
            ),
            cargo(&format!("{REDIS_TOPOLOGY_TEST} sentinel::")),
            cargo(&format!("{CACHE_TOPOLOGY_TEST} sentinel::")),
            cargo(&format!("{SECURITY_TOPOLOGY_TEST} sentinel::")),
        ],
        // 只有 sync_processes 读 SQL 变量，MySQL 与 TiDB 业务库只跑它；引擎用例与 SQL 后端无关，在 pg 上跑一次。
        ("search-engines", Target::Sql(Sql::Pg)) => vec![
            search_engines_up(),
            cargo(&format!(
                "{SEARCH_ENGINES_TEST} -- --include-ignored --skip shared_database_contract --skip shared_database_sync --skip sync_processes::relay_entry"
            )),
        ],
        ("search-engines", _) => vec![
            search_engines_up(),
            cargo(&format!(
                "{SEARCH_ENGINES_TEST} sync_processes:: -- --include-ignored --skip sync_processes::relay_entry"
            )),
        ],
        (other, target) => unreachable!("round {other} has no command for {}", target.label()),
    }
}

/// 轮次自己拉起的拓扑容器在轮次结束后停掉，无论成败；共享服务由 verify-all 统一停。
pub(super) fn teardown(name: &str, target: Target) -> Vec<Step> {
    match (name, target) {
        ("redis-cluster", _) => vec![step(
            "docker",
            &format!("compose --profile redis-cluster stop {REDIS_CLUSTER_NODES}"),
        )],
        ("redis-sentinel", _) => vec![step(
            "docker",
            &format!("compose --profile redis-sentinel stop {REDIS_SENTINEL_NODES}"),
        )],
        ("seaorm-replica", _) => vec![step(
            "docker",
            "compose --profile replica stop pg-primary pg-replica",
        )],
        ("task-sql" | "auth" | "fly", Target::Sql(Sql::Pg)) => {
            vec![step("docker", PG_CLUSTERS_STOP)]
        }
        // 中断用例被 nextest 超时杀掉时 Drop 不执行，容器会停在 stopped；对运行中的容器 docker start 没有副作用。
        ("event-durable", Target::Sql(Sql::Pg)) => vec![step("docker", "start kxed-test-pg")],
        ("event-durable", Target::Sql(Sql::Mysql)) => vec![step("docker", "start kxed-test-mysql")],
        ("event-durable", Target::Sql(Sql::Tidb)) => vec![step("docker", "start kxed-test-tidb")],
        ("event-durable", Target::Kv(Kv::Redis)) => {
            vec![step("docker", "start kxed-task-test-redis")]
        }
        ("event-durable", Target::Kv(Kv::Valkey)) => {
            vec![step("docker", "start kxed-task-test-valkey")]
        }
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

/// 文档里抄写的轮次命令片段，键是识别副本的标志串：含标志串的文档代码必须包含对应的完整片段。
pub(crate) fn documented() -> [(&'static str, String); 4] {
    [
        ("!test(/^paused::/)", TASK_SQL_FILTER.to_owned()),
        (
            "--lib --test task_storage_sql -E",
            format!("cargo {TASK_SQL_NEXTEST}"),
        ),
        ("--test task_storage_redis", format!("cargo {TASK_KV_TEST}")),
        (
            "--renew-anon-volumes task-redis task-valkey",
            format!("docker {TASK_KV_COMPOSE}"),
        ),
    ]
}

pub(super) fn task_sql_filter(sql: Sql) -> String {
    let excluded = match sql {
        Sql::Pg => [SQLITE_ONLY, MYSQL_PROTOCOL_ONLY].join(" | "),
        Sql::Mysql => [SQLITE_ONLY, PG_ONLY, NOT_GROUPED].join(" | "),
        Sql::Tidb => [SQLITE_ONLY, PG_ONLY, NOT_TIDB].join(" | "),
    };
    format!("({TASK_SQL_FILTER}) & !({excluded})")
}
