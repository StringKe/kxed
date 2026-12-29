# 贡献指南

在仓库根目录运行 `cargo xtask doctor` 检查工具。Rust 版本由 [rust-toolchain.toml](rust-toolchain.toml) 固定，`cargo xtask` 别名已带 `--locked`。

## 先选检查范围

| 改动 | 本地检查 |
| --- | --- |
| 文档和教程 | [严格检查、教程运行和首页消费者](#文档维护) |
| 新增或修复能力 | [同步清单](docs/maintainers/WRITING.md#哪些改动要一起写)、受影响模块与曾失败的行为用例 |
| 代码或可执行配置 | `cargo test --locked -p xtask`、`cargo xtask code-shape` 和受影响模块的行为测试 |
| 存储适配器 | [本地测试服务](#本地测试服务)，选择真实后端 |
| 部署或性能 | [部署和性能验证](#部署和性能验证) |
| 发布 | [发布流程](docs/maintainers/RELEASING.md) |

## 仓库规则

- 先按[仓库布局](docs/maintainers/LAYOUT.md)选择模块。应用通过 `kxed` 接入，集群节点、连接和放置细节保留在运行时内部。
- 使用根 `target/`，各工作区以自身 `Cargo.toml` 的调试配置为准。改根锁后运行 `cargo xtask fuzz lock` 并同步提交 `fuzz/Cargo.lock`。
- 代码与配置每文件最多 350 行，纯测试文件最多 500 行，样式文件和 `Cargo.toml` 不设行数上限。连续注释最多 3 行。按职责拆模块，含子模块时用 `mod.rs`。禁止用编号分片。
- 按[命名规范](docs/maintainers/NAMING.md)命名。工作区拒绝不安全代码和失效的 rustdoc 内链。FFI 例外限定在最小范围，说明原因。
- 提交使用 `type(scope): 简体中文说明`，每次提交只包含一项可独立验证的改动。行为变化同次更新测试、文档和变更记录。

## 文档维护

按[文档写法与检查](docs/maintainers/WRITING.md)选择页面。公开名字变更同步导出表、术语表与 `tools/xtask/src/docs_check/renames/`。预发布期间直接替换旧接口，跨版本过渡需单独确认。

### 改动如何同步到手册

先找用户可以观察到的变化。新编译开关从[能力表](docs/reference/CAPABILITIES.md)进入，插件从[注册入口](crates/plugins/docs/README.md)进入，运维参数从[内建命令](docs/guide/04-commands.md#内建命令)进入。修复失败路径时，把触发条件、处理结果和恢复方式写进对应手册，在[排错页](docs/guide/troubleshooting.md)补充可检索的现象。

| 核对对象 | 本地命令 | 要看什么 |
| --- | --- | --- |
| 索引、链接、示例引用和字段名 | `cargo xtask docs-check --strict-prose` | 检查会读到尚未跟踪且未被忽略的文件。新页面要接入上层索引 |
| 主包特性 | [按清单比对](docs/maintainers/WRITING.md#检查主包特性是否都有入口) | 每个开关在特性列出现一次，链接指向实际接入说明 |
| 可运行教程 | `cargo xtask guide-check` | 生成工程、编译并核对标记为可执行的命令和预期输出 |
| 由包引入的 Rust 文档样例 | `cargo xtask gate --only doctest` | 对照哪些代码块实际编译、哪些依赖应用上下文 |
| 首页工程 | [README consumer](#readme-consumer) | 区分当前源码、本地打包与注册表上的发布版本 |

变更后的用户操作还要按真实入口核实。比如修复独立监听的请求体限制，就要分别从主地址和独立地址调用，并在限制上下各取一个样例。

## 测试原则

通过实际响应、持久化结果、退出码或编译结果验证行为。覆盖失败和恢复。外部服务缺失时记录 `UNKNOWN` 并说明缺少的条件。

使用 `crates/core/src/testing/limits.rs` 的共享期限。等待状态变化用条件轮询。新增不可信输入解析器要补 fuzz 用例，新增并发原语要覆盖关键交错。

## 前置工具

| 工具 | 用途 | 安装方式 | 缺失后果 |
|---|---|---|---|
| rustup | 全仓构建与工具链管理 | 按 [rustup.rs](https://rustup.rs/) 安装，自动按 `rust-toolchain.toml` 装配 `1.101.0` | 无法构建 |
| cargo-nextest | gate 测试与 `task-sql` 轮次 | `cargo install --locked cargo-nextest` | 对应步骤 FAIL |
| cargo-audit | gate 的 `advisory` 漏洞审计 | `cargo install --locked cargo-audit` | 该步 FAIL |
| cargo-deny | release `license` | `cargo install --locked cargo-deny` | 该步 FAIL |
| cargo-xwin | gate 的 `windows-check` 交叉检查 | `cargo install --locked cargo-xwin`（首次自动缓存 MSVC SDK） | 该步 FAIL |
| cargo-fuzz | `fuzz run/replay/cmin` | `cargo install cargo-fuzz --version 0.13.2 --locked` | fuzz 命令 FAIL |
| fuzz nightly | gate 的 `fuzz-check` 编译检查 | `rustup toolchain install nightly-2026-10-01 --profile minimal` | 该步 FAIL |
| vp（Vite+） | 浏览器脚本与 Vite 插件检查、单测、打包与回归 | `curl -fsSL https://vite.plus \| bash`，并在 `crates/livecell/web`、`crates/plugins/assets/rpc-ts/client` 与 `crates/plugins/assets/vite-plugin` 执行 `npm ci` | 该步 FAIL |
| npx | OpenAPI `redocly` 校验 | Node.js 22.12+（随 `vp` 提供） | 该步 FAIL |
| JDK | 编译并运行生成的 Java 21 客户端样例 | JDK 21+（`javac` 与 `java` 在 PATH） | 该步 FAIL |
| curl | `rpc-targets` 抓取 `/openapi.json` | 系统自带 | 该步 FAIL |
| PHP | 检查并运行生成的 PHP 8.2 客户端样例 | PHP 8.2+（含 `curl` 与 `json` 扩展） | 该步 FAIL |
| Composer | 安装 PHP 客户端样例依赖 | Composer 2 | 该步 FAIL |
| Chrome | `LiveBrowser` 与浏览器端到端回归 | 本机 Chrome（可用 `KXED_BROWSER_CHROME` 指定路径） | 该步 FAIL |
| docker | 本地测试服务、故障注入、容器冒烟与部署校验 | Docker Desktop 或 OrbStack | 相关步骤 FAIL 或记 UNKNOWN |
| kubectl | 渲染 Kustomize 与操作 kind 集群 | 对应平台发行包 | 该步 FAIL |
| kind | `k8s-runtime` 与 `k8s-rolling` | kind v0.33+（`brew install kind`） | 该步 FAIL |
| helm | 安装 Envoy Gateway 与 Traefik 控制器 | Helm 4（`brew install helm`） | 该步 FAIL |
| openssl | 生成本地 Compose 与静态校验测试密钥 | 系统自带或包管理器安装 | 该步 FAIL |

编译缓存可选：`bash tools/kache-setup.sh` 装 kache 2.5.1 并设为用户级 `rustc-wrapper`，本机各 worktree 互相复用编译产物；1Password 里读得到 R2 凭据时，再与其他开发者和 CI 共用 R2 远端，读不到只用本地缓存。临时绕开用 `KACHE_DISABLED=1`。CI 只有 push 到 `main` 的任务写远端，PR 只读。

## 本地门禁

首次检出先运行 `cargo xtask hooks install`，用 `cargo xtask hooks status` 确认钩子已启用。提交与推送钩子范围见[提交和推送检查](AGENTS.md#提交和推送检查)与[推送前快检](tools/xtask/README.md#推送前快检)，改动人另跑受影响的行为测试。

远端 CI 执行 `ci-fast`，需要在本地复现时可手动运行。发版前执行完整门禁 `cargo xtask gate`。两条命令均支持 `--list`、`--only <step>` 与 `--from <step>`。

| 阶段 | 检查步骤 |
| --- | --- |
| 工具链与规范 | `msrv`、`fmt`、`xtask-test`、`code-shape`、`manifest-check`、`docs-check` |
| 依赖、平台与并发 | `advisory`、`fuzz-check`、`windows-check`、`loom` |
| 静态分析与测试 | `clippy`、`clippy-default`、`clippy-backends`、`test-build`、`test`、`doctest` |
| 示例与浏览器资源 | `examples-and-guides`、`browser-check`、`browser-test`、`browser-bundle`、`browser-assets-clean` |
| 客户端与 Vite | `vite-plugin-check`、`rpc-targets`、`vite-emit`、`vite-integration` |
| 集群与浏览器回归 | `smoke-build`、`cluster-smokes`、`browser-regression` |

改打包元数据、许可、rustdoc 或部署模板后，另跑 `cargo xtask release` 和 `cargo xtask publish-plan`。

### Fuzz

见 [fuzz 使用说明](fuzz/README.md)。

### 宏诊断快照

过程宏与 `on_unimplemented` 的编译报错快照位于以下目录。

- `crates/kxed/tests/ui/fail` 与 `fail_all_features`
- `crates/runtime/tests/procedure/ui/fail`
- `crates/plugins/tests/seaorm/ui/fail` 与 `crates/plugins/tests/rollups/ui/fail`
- `crates/view/tests/ui`

调整报错文案后用 `TRYBUILD=overwrite` 刷新快照并逐行审查 `git diff`，最后去掉变量重跑确认：

```bash
TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui
TRYBUILD=overwrite cargo test --locked -p kxed-runtime --features procedure,testing --test procedure_ui
TRYBUILD=overwrite cargo test --locked -p kxed-plugins --features seaorm --test seaorm_audit_ui
TRYBUILD=overwrite cargo test --locked -p kxed-plugins --features rollups --test rollups_macro_ui
TRYBUILD=overwrite cargo test --locked -p kxed-view --test view_macro_e2e
```

### README consumer

`cargo xtask readme-consumer --out <dir>` 从首页提取工程，用本地打包的 crate 构建，检查 `GET /` 和正常退出。输出目录需要为空。发布后加 `--crates-io` 检查注册表中的版本。命令会验证首页请求，RPC 请求与未知路径的预期状态需按[首页](README.md)另行核实。

## 可靠性聚合

发布前以 Linux root 身份运行 `cargo xtask reliability`。macOS 可用 OrbStack 特权容器。用 `--list` 查看步骤，`--only <step>` 复测单项。任一步为 `FAIL` 或 `UNKNOWN` 时返回非零退出码。

| 步骤名 | 运行前提与覆盖范围 |
|---|---|
| `freeze-linux` | Linux 环境；校验进程冻结前用 `F_GETLK` 避开共享 SQLite 写锁、读 `/proc/<pid>/stat` 确认已停住的基础设施 |
| `resident-orchestrator` | 运行 R0-R14 稳态、冻结、崩溃接管、分区与滚动自排空门禁（见 [BENCH 第 3.5 节](benchmark/docs/BENCH.md#35-resident-多进程门禁)） |
| `fabric-over-limit` | 运行 33 个真实节点验证超出 32 成员上限时的放置面 fail-closed 与恢复（见 [BENCH 第 3.4 节](benchmark/docs/BENCH.md#34-多进程-fabric-门禁)） |
| `task-partition` / `task-partition-vm` | Docker 或四台 QEMU guest（`cargo xtask vm up`）下验证 Task 集群分区与数据源断网接管 T-DS |
| `vm-suspend` | 基于 QEMU QMP 暂停整台 owner 虚拟机 6s，验证对端单调钟领先检测 R15 |
| `db-outage` / `slow-disk` / `disk-full` | 覆盖 C4 五后端断连黑洞、C5 `fsfreeze` 慢盘与 C5b 数据卷写满恢复（见 [RELIABILITY](docs/maintainers/RELIABILITY.md)） |
| `rooms-cluster` / `mixed-cluster` / `shutdown-load` | 覆盖 C2 游戏房间、C6 全能力混合故障与带负载 SIGTERM 及本地滚动替换 |
| `fly-cluster` / `notify-relay` / `upgrade-mix` | 覆盖 C3 多租户后台主机故障、容器分区、跨版本通知拒收与基线镜像滚动混跑 |

## 收尾验证

对已提交的版本执行 `cargo xtask verify-all`。默认要求 `git status --porcelain` 没有输出。临时排查可以加 `--allow-dirty`，报告会注明有未提交改动。

依次检查 `gate`、`release`、`bench`、`deploy`、`services-up`、`rounds`、`fuzz`、`reliability`、`readme-consumer`。运行中状态写入 `target/verify-all/`，全部阶段结束后按需生成至被 git 忽略的本机目录 `docs/verification/`。出现 `FAIL` 或 `UNKNOWN` 时返回非零退出码。

用 `--only` 或 `--skip` 缩小范围后，结果只覆盖所选阶段。用 `--sql`、`--kv` 选择后端，`--fuzz-seconds` 控制模糊测试时长。

## 本地测试服务

`#[ignore]` 真实存储集成测试与本机基准诊断共用根目录 `compose.yaml`（绑定 `127.0.0.1:25xxx`）。首次运行前将 `.env.example` 复制为 `.env` 填入随机字母数字口令（切勿让 shell 自动加载该文件）：

| 启动命令 | 暴露服务与端口 | 服务轮次 |
|---|---|---|
| `docker compose up -d --wait` | `pg`（25432）、`mysql`（25306）、`redis`（25379） | 常规 SQL、ORM、认证、缓存、会话与共享限流轮次 |
| `docker compose --profile tidb up -d` | `tidb`（25400）及建库初始化容器 | TiDB 各轮次 |
| `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey` | `task-redis`（25380）、`task-valkey`（25381） | `task-kv` 等会暂停或杀容器的专用 KV 轮次 |
| `docker compose --profile redis-cluster ...` / `--profile redis-sentinel ...` | 6 节点集群（25391-25396）/ 主从加 3 哨兵（25382-25386） | `redis-cluster` 与 `redis-sentinel` 拓扑故障转移轮次 |
| `docker compose --profile search up -d` / `--profile storage up -d --wait rustfs` | 五种外部检索引擎 / `rustfs` S3 存储（25900） | `search-engines` 与 `upload-s3` 轮次 |
| `docker compose --profile tools build ...` | 构建 `netfilter` 与五种 `*-faketime` 本地辅助镜像 | 黑洞网络隔离与服务端墙钟跳变测试 |

推荐直接运行 `cargo xtask services rounds`（支持 `--sql pg,mysql,tidb`、`--kv redis,valkey`、`--s3 rustfs`、`--only <round>` 与 `--affected <rev>`；测最低版本用 `services floor`）。手工单跑时先在子 shell 执行 `eval "$(cargo xtask services env ...)"` 再按下表调用。

### SQL 与 ORM 真实库轮次

| 轮次 | 后端 | 执行命令与覆盖要点 |
|---|---|---|
| `task-sql` | pg、mysql、tidb | `cargo nextest run --profile sql --locked -p kxed-runtime --all-features --run-ignored all --lib --test task_storage_sql -E '(<基础筛选>) & !(<本后端排除项>)'`，基础筛选为 `(binary(task_storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) \| (kind(lib) & test(/^task::storage::sql::transaction::tests::/))`（pg 另先起 `pg-clusters` 验证跨集群同名库拒绝） |
| `task-sql-pause` | pg、mysql、tidb | `cargo test --locked -p kxed-runtime --all-features --test task_storage_sql paused:: -- --include-ignored`（独立串行暂停容器） |
| `task-sql-clock` | pg、mysql、tidb | 同上 nextest 筛选 `binary(task_storage_sql) & test(/^server_clock::<postgres\|mysql\|tidb>::/)`（自起 faketime 容器跳变服务端墙钟） |
| `task-sql-blackhole` | pg、mysql、tidb | 同上 nextest 筛选 `binary(task_storage_sql) & test(/^faults::blackholed::/)`（自起容器注入黑洞，含 MySQL TLS 关池回归） |
| `resident-sql` | pg、mysql、tidb | `cargo test --locked -p kxed-example-resident-sql -- --ignored --test-threads=1`（验证断连、冻结与黑洞下 fence 单调与 CAS 防覆盖） |
| `seaorm` | pg、mysql、tidb | 按后端开启 `seaorm-postgres` 或 `seaorm-mysql` 特性运行 `--lib --test seaorm_audit --test seaorm_tenant`（mysql 另加 `--test seaorm_proxy_topology`，跳过子进程入口 `migration_process::holder_entry`） |
| `seaorm-replica` | pg | 重建 `replica` 主从容器后运行 `cargo test --locked -p kxed-plugins --features seaorm-postgres --test seaorm_read_replica -- --ignored` |
| `auth` / `fly` | pg、mysql、tidb | 分别运行 `kxed-plugins` 与 `kxed-livecell` 的 `--lib -- --ignored`（非 pg 加 `--skip postgres_`，覆盖跨库事务删除拦截） |
| `auth-sql-pause` / `auth-sql-blackhole` | pg、mysql、tidb | 运行 `kxed-plugins --all-features --test auth_outage_sql` 的 `paused::` 与 `blackholed::` 用例，验证 1s 超时封顶与撤销一致性 |
| `search-db` / `search-sync` | pg、mysql、tidb | 运行 `kxed-plugins --all-features --test search_integration` 的 `shared_database_contract`（含方言全文检索）与 `shared_database_sync`（tidb 跳过触发器用例） |
| `notify` / `features` / `settings` | pg、mysql、tidb | 分别运行 `kxed-plugins` 的 `--test notify_integration`、`--test features_integration` 与 `--test settings_integration` 的 `shared_database_contract -- --ignored`，验证方言迁移、并发冲突与多进程收敛 |
| `session-sql` / `plugin-stack` | pg、mysql、tidb（stack 随 pg） | 按后端特性运行 `kxed-plugins --test session_sql_shared`；`kxed-example-plugin-stack --test integration notes_schema` |

`task-sql` 按引擎特性自动排除专属用例（完整筛选逻辑见 `tools/xtask/src/services/commands.rs`）。

### KV、检索与对象存储轮次

| 轮次 | 后端 | 执行命令与覆盖要点 |
|---|---|---|
| `task-kv` | redis、valkey | 先运行 `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey`，再分常规批与容器故障批运行 `cargo test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry`，最后跑 `kxed-smoke` 跨进程控制测试 |
| `event-durable` | pg、mysql、tidb、redis、valkey | 用 nextest 分非中断与 `outage_` 两步运行 `kxed --all-features --run-ignored only --test durable_event` 下的 `durable_event::backends::*` |
| `cache` | redis、valkey | 依次运行 `kxed` 的 `webhook_replay::`、`cli_exclusive_redis` 与 `kxed-plugins --features cache-redis --lib --test cache_redis` |
| `session` | 随 `--sql pg` | `cargo test --locked -p kxed-plugins --features session-redis --lib --test session_redis_blackhole -- --ignored` |
| `redis` | 随 `--sql pg`、`--kv valkey` | 运行 `kxed-plugins --all-features --test redis_real_server`，黑洞换连用例单独串行执行 |
| `security-shared` | 随 `--sql pg`、`--kv valkey` | 运行 `kxed-plugins --features security-redis --lib -- --ignored shared processes_share_one_handler_counter_in_redis`（含墙钟跳变用例） |
| `redis-cluster` / `redis-sentinel` | `--only` 或 `verify-all` | 重建对应集群或哨兵拓扑后，依次运行 `kxed-plugins` 的 `--test redis_topology`、`--test cache_topology`、`--test security_topology`（cluster 另含 `--test session_topology`）故障切换与分区用例 |
| `search-engines` | pg、mysql、tidb（`--only`） | 拉起五个外部检索引擎后运行 `kxed-plugins` 全引擎读写、进程同步与容器停机暂停恢复测试 |
| `upload-s3` | rustfs | 拉起 `rustfs` 初始化桶后，依次运行 `kxed-plugins --features object-store-multipart,object-store-s3 --test object_store_s3` 与 `kxed-plugins --features livecell-object-store --test livecell_upload_s3` |

## 部署和性能验证

修改 Dockerfile 或 `deploy/` 清单后，须构建真实 `kxed-full-backend:local` 镜像并执行容器、EC2 代理与 Compose 冒烟：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
tests/deploy/ec2-proxy-smoke.sh
deploy/compose/smoke.sh n1
```

修改热路径、Fabric 或 Resident 放置逻辑时，按 [性能与容量验收第 5 节](benchmark/docs/BENCH.md#5-可重复运行命令) 与 [benchmark README](benchmark/README.md#运行) 运行对应的 release 基准与多进程门禁。

## Pull request 证据

按 [PR 模板](.github/pull_request_template.md) 写清变更与影响、同步更新的文档、最终提交上的验证结果。附实际命令和证据位置，缺少环境时写明补验条件。
