# 2026-10-11 本机运维命令层收口定向验证

本记录收录应用内运维命令层的串行收口验证：`#[kxed::main]` 记录 argv 并由 `App::run()` 分发；kxed-core 的 `command` 合同与 `#[derive(Command)]`；facade 的 clap 命令树、渲染、退出码与内建命令 `about`、`routes`、`config check`、`config show`、`event list`、`stat`；Task 与 Cron 的 `task`、`task dead`、`cron` 命令及其类型擦除 API；management 的 `GET /stat` 与 Fabric `KIND_NODE_STAT`；SeaORM、Search、Auth、Session、Resident、Fly 的 plugin 命令；删除 `KXED_CONFIG_CHECK` 与 `App::run_command`；prelude 的 `get`、`post` 改为 `MethodRoute`；示例、部署模板、xtask 与文档同步。

| 项 | 结论 |
| --- | --- |
| 编译与静态检查 | fmt、两组 `cargo check --workspace --all-targets`、workspace all-features clippy、code-shape、manifest-check、docs-check PASS |
| 测试 | 受影响 23 个包 all-features nextest 3893 个、5 个包默认 feature nextest 792 个、xtask 516 个、doctest PASS |
| gate 单步 | advisory、fuzz-check、examples、guide-check、smoke-build、cluster-smokes PASS |
| release 单步 | package、license、deploy-static、deploy-template PASS |
| 真实库轮次 | task-sql、session-sql、auth、fly、search-db 在 PostgreSQL 与 MySQL 上各一次，session（Redis），task-kv 在 Redis 与 Valkey 上各一次，全部 PASS |
| 复核修复 | 四份复核报告的条目修复后重跑定向项，全部 PASS，见「复核修复后的定向验证」；真实库轮次与 release 单步没有在修复后的工作区上重跑 |
| 手工演示 | kxed-smoke 的命令在修复后的工作区上实际执行，输出见「命令演示」 |
| 未运行 | 见「未运行」表 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `535326fa` 之后 `c2276880` 至 `40f4b1b5` 的 6 个提交，最后一个代码提交 `40f4b1b5`。「结果」表取自复核修复之前的工作区，「复核修复后的定向验证」与「命令演示」取自修复之后、提交之前的工作区，这份工作区与 `40f4b1b5` 的树除本记录与索引行外逐字节相同；「拆分后的逐提交检查」在各提交单独检出后运行 |
| 主机 | macOS 27.0，arm64，18 逻辑核 |
| 工具链 | rustc 1.98.1，cargo-nextest；fuzz-check 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml` 的 pg、mysql、redis，`task` profile 的 task-redis、task-valkey；轮次结束后停止 |
| 新增依赖 | clap 4.6.7、comfy-table 8.0.1、anstream 1.0.0、anstyle 1.0.14 及其传递依赖共 16 个包；unicode-width 0.1.14 与 0.2.2 并存；`fuzz/Cargo.lock` 由 `cargo xtask fuzz lock` 同步 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `stdagent sync --strict`、`stdagent status`、`stdagent budget --rendered` | PASS | 5 个生成文件更新；budget 只有既有的 SOFT 提示 |
| `cargo update --workspace`、`cargo xtask fuzz lock` | PASS | 根锁只新增 16 个包，kxed-plugin-session 加 futures-util，task-queues 去掉 subtle |
| `cargo fmt --all`、`cargo fmt --all --check` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features` | PASS | 首轮 FAIL：prelude 的 `get`、`post` 改为 `MethodRoute` 后 facade 测试、benchmark 与 `build_generation` 用例共 34 处不匹配，修正后 PASS |
| `cargo check --locked --workspace --all-targets` | PASS | |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS | 首轮 6 处 FAIL（`expect_err`、`type_complexity`、`large_enum_variant`、`explicit_auto_deref`、`trim_split_whitespace`）修正后 PASS |
| `cargo nextest run --locked --all-features --no-fail-fast -p kxed -p kxed-core -p kxed-macros -p kxed-fabric -p kxed-task -p kxed-event -p kxed-presence -p kxed-resident -p kxed-plugin-seaorm -p kxed-plugin-search -p kxed-plugin-auth -p kxed-plugin-session -p kxed-plugin-livecell -p kxed-livecell-fly -p kxed-plugin-object-store -p kxed-plugin-i18n -p kxed-plugin-redis -p kxed-smoke -p kxed-example-task-queues -p kxed-example-plugin-stack -p kxed-example-mailer -p kxed-example-fly-tenant -p kxed-example-full-backend` | PASS | 3893 个，含 `kxed-smoke::cli` 18 个真实进程用例、`cli_command`、`command_conflict` 与 `macro_ui`；首轮 12 个 FAIL 修正后 PASS，见「首轮失败与修正」 |
| `cargo nextest run --locked --no-fail-fast -p kxed -p kxed-smoke -p kxed-plugin-seaorm -p kxed-plugin-session -p kxed-plugin-auth` | PASS | 792 个，默认 feature |
| `TRYBUILD=overwrite cargo test --locked -p kxed --test macro_ui`（默认与 all-features 各一次） | PASS | 新增 3 份 `.stderr` 并核对首条：`command_declaration`（12 条宏报错，无 warning）、`command_missing_impl`（E0277 `derives Command but does not implement it`）、`command_field_type`（两条 `Duration: FromStr`）；`main_entry` 增加无返回类型一例，`config_section_derive` 的提示加上 `or secret` |
| `cargo test --locked -p xtask` | PASS | 516 个 |
| `cargo xtask code-shape` | PASS | 4263 个文件；首轮 1 处 6 行注释块 FAIL 修正后 PASS |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask gate --only docs-check` | PASS | 首轮 60 条 FAIL（旧名字、LAYOUT 目录、错误码、prelude 表、`#[non_exhaustive]` 清单）修正后 PASS |
| `cargo xtask gate --only advisory` | PASS | 三份锁 |
| `cargo xtask gate --only fuzz-check` | PASS | 含 nightly 编译 |
| `cargo xtask gate --only doctest` | PASS | |
| `cargo xtask gate --only examples-and-guides` | PASS | guide-check 执行了 `cargo run -- task dead list` 与 `cargo run -- orders charge 7` |
| `cargo xtask gate --only smoke-build`、`--only cluster-smokes` | PASS | fly-tenant 的 `config check` 预检、零环境进程 smoke、livecell-cluster-smoke、task-cluster-smoke |
| `cargo xtask release --only package` | PASS | 25 个 crate 打包，facade 与 direct consumer 运行 |
| `cargo xtask release --only deploy-static` | PASS | |
| `cargo xtask release --only license` | PASS | 新增依赖通过 `cargo deny check licenses` |
| `cargo xtask release --only deploy-template` | PASS | 模板镜像构建期 `my-app config check` 通过，容器 `/readyz` 200 |
| `cargo xtask services rounds --sql pg --only task-sql`、`--sql mysql --only task-sql` | PASS | 349 与 343 个，含新增 `operations::*` 三个与 `the_dead_census_counts_what_the_pages_list` |
| `cargo xtask services rounds --sql pg --only session` | PASS | Redis 5 个，含 `redis_count_scans_every_page` |
| `cargo xtask services rounds --sql <pg\|mysql> --only session-sql` | PASS | |
| `cargo xtask services rounds --sql <pg\|mysql> --only auth` | PASS | |
| `cargo xtask services rounds --sql <pg\|mysql> --only fly` | PASS | |
| `cargo xtask services rounds --sql <pg\|mysql> --only search-db` | PASS | |
| `cargo xtask services rounds --kv redis --only task-kv`、`--kv valkey --only task-kv` | PASS | 各 104 个，含 Lua `census` 操作 |

## 首轮失败与修正

| 失败 | 修正 |
| --- | --- |
| Fabric、dispatch、Task、Event、Presence、Resident 六处 wire golden：`KIND_RESERVED` 提到 32 后指纹与版本不符 | `HELLO_VERSION` 抬到 12，各 golden 追加版本 12 的条目 |
| `#[derive(Command)]` 的 rustdoc 切分把空的 `///` 行丢掉，about 与 long_about 连成一段 | `doc_lines` 改用 `split('\n')` |
| `command_conflict`：有命令冲突时 `config check` 以 70 退出 | 分发时对 `config check` 放行，由报告列出冲突并以 78 退出 |
| `kxed-smoke::cli config`：serve 遇到 `fabric.allow_process_local` 的非法取值退出 1；`config check` FAIL 时 `cluster_consistent` 为空 | 退出码按错误 source 链判定配置错误并认 `FabricConfigError`；指纹在配置加载后立即计算（复核后改为全部判定之后计算，见「复核修复后的定向验证」） |
| `startup_log`：启动档命令启动失败不写 `startup failed` 日志 | `run_booted` 的启动失败分支补上同一条 error 日志 |
| `task cancel` 对已取消的 Task 再次取消，用例期望 `too late: cancelled` | 存储层对重复取消返回 `Cancelled`（幂等），三处用例按既有语义改正 |
| `stat --remote`：单节点输出不含 plugin 段落；多节点表的 `residents`、`mailbox` 在没有 Resident 时为 null，汇总不可加 | 单个可达节点输出完整 `/stat` 文档；表里没有 Resident 的节点记 0（复核后输出形状改为不随节点数变化，完整文档在 `--json` 的 `nodes[].stat` 里） |
| `stat --cluster` 在 Fabric session 建好前对成员 ask 返回 PeerDead | 用例改为轮询到两个成员都应答 |
| 本地 `stat` 用例按嵌套 JSON 断言 | 按实际的 Record 键（`dead_letters`、`tasks_scheduled`、`cron_next_due_ms`、`storage_backend`）断言 |

## 复核修复后的定向验证

四份复核报告（行为、安全、体验、文档一致性）的条目逐条核实并修复后，在修复后的工作区上重跑下列定向项。

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all --check` | PASS | |
| `cargo check --locked --workspace --all-targets` | PASS | 默认 feature |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS | 首轮 1 处 `redundant_closure` 修正后 PASS |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed-core -p kxed-macros -p kxed-task -p kxed -p kxed-smoke -p kxed-resident -p kxed-plugin-auth -p kxed-plugin-search -p kxed-plugin-seaorm -p kxed-plugin-session -p kxed-plugin-livecell -p kxed-livecell-fly -p kxed-example-plugin-stack -p kxed-example-task-queues -p kxed-example-mailer -p kxed-example-fly-tenant` | PASS | 3195 个，含 `kxed-smoke::cli` 真实进程用例、`command_conflict`、`cli_command`、`macro_ui` 与新增的 `kxed-example-fly-tenant::totp_import` |
| `cargo nextest run --locked --no-fail-fast -p kxed-core -p kxed-macros -p kxed-task -p kxed -p kxed-smoke` | PASS | 1748 个，默认 feature |
| `cargo nextest run --locked --no-fail-fast --all-features -p kxed -p kxed-smoke -p kxed-example-mailer -p kxed-example-fly-tenant`、默认 feature 的 `-p kxed -p kxed-smoke` | PASS | 851 与 658 个。上面两轮之后 `config check` 改为经线程内 subscriber 写 lenient 告警，并新增 `a_lenient_check_passes_and_still_warns_on_stderr`，这一行是改动后在受影响包上的补跑；首轮 1 个 FAIL（线程内 subscriber 让日志变量的判定失效）修正后 PASS |
| `TRYBUILD=overwrite cargo nextest run --locked -p kxed --test macro_ui`（默认与 all-features 各一次） | PASS | `config_section_derive.stderr` 的提示加上 `secret_keys`，其余 `.stderr` 不变 |
| `cargo test --locked -p xtask` | PASS | 516 个 |
| `cargo xtask code-shape` | PASS | 4268 个文件 |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask gate --only docs-check` | PASS | 首轮 1 条 FAIL（教程 09 一段超过 300 字）拆段后 PASS |
| `cargo xtask gate --only doctest` | PASS | 含新增的 `command_group!` 示例 |
| `cargo xtask gate --only guide-check` | PASS | 教程 09 的 `orders charge 7` 输出改为 `order  7` |
| 终端确认（`expect` 驱动的伪终端） | PASS | 答 `n` 输出 `Cancelled.` 并退出 1；答 `y` 执行并退出 0；提示带环境名与完整命令行 |

修复前先复现的两条：

| 条目 | 复现 | 修复后 |
| --- | --- | --- |
| 配了带 `cluster_consistent` 的 plugin section 却没注册 plugin，`config check` 漏报 | 给用例的 section 加 `cluster_consistent = ["limit"]` 后 `a_configured_section_without_its_plugin_fails_the_check_and_start` FAIL，报告是 `config check: PASS` | 指纹改在全部判定之后计算，同一用例 PASS |
| 每条启动档命令的 stderr 多一行 slow poll 警告 | 临时计时定位到 `RuntimeViewPlugin::start` 里 `compose_runtime` 的 `PrometheusBuilder::install_recorder`：进程里第一次安装 recorder 要校准时钟源，同步耗时约 200ms | 安装放到 `spawn_blocking`；`kxed-smoke task list` 的 stderr 为空，服务进程启动日志里也没有这一行 |

没有在修复后的工作区上重跑的项：「结果」表里的真实库轮次、`cargo xtask release` 单步、advisory、fuzz-check、smoke-build 与 cluster-smokes。修复没有改动 Task 存储、session 与 auth 存储、依赖锁、部署文件与 wire 格式；这些项对修复后的工作区是 UNKNOWN。

## 拆分后的逐提交检查

每个提交在独立 worktree 里 `git checkout --detach` 后分别运行 `cargo check --locked --workspace --all-targets --all-features` 与 `cargo xtask gate --only docs-check`。

| 提交 | subject | check | docs-check |
| --- | --- | --- | --- |
| `c2276880` | feat(fabric): 新增 KIND_NODE_STAT 并把 KIND_RESERVED 提到 32 | PASS | PASS |
| `d4972b05` | feat(core): 命令合同、#[derive(Command)] 与 ConfigSection 的 secret 识别 | PASS | PASS |
| `489f7dbb` | feat(task): 按 id 读取与取消、按名列 Cron、立即触发与死信计数 | PASS | PASS |
| `0c19cd7f` | feat(plugins): seaorm、search、auth、session、resident、fly 的运维命令 | PASS | PASS |
| `0b1a79ad` | feat(kxed): 应用内运维命令层，删除 KXED_CONFIG_CHECK 与 App::run_command | PASS | PASS |
| `40f4b1b5` | test(smoke): 命令层真实进程用例与命令冲突用例 | PASS | PASS |

`0b1a79ad` 之前的提交里带 `#[kxed::main]` 的 binary 仍在旧入口上；`seaorm-command-process` 的迁移说明随 `0b1a79ad` 落地，命令进程从这个提交起才存在。

## 命令演示

服务进程：`target/debug/kxed-smoke`，HTTP 与 management 绑 `127.0.0.1:0` 并写 `server.addr_file`，共享缺省 SQLite Task 存储。先关闭 ledger，提交一条立即执行的 `Settle`（进死信）与一条延后 1 小时的 `Settle`。

`kxed-smoke --help`：

```text
Start the server with no command or with serve; run one operations command and exit otherwise

Usage: kxed-smoke [OPTIONS] [COMMAND]

Commands:
  serve     Start the server, same as running without a command
  about     Show the app version, build info, compiled features, registered plugins and effective listen addresses
  config    Check and show the configuration that serve uses
  cron      List Cron schedules and trigger one now
  event     List declared events and their subscribers
  resident  List Resident declarations
  routes    List the HTTP and WebSocket routes of the app, its plugins and kxed, with the listener each one is on
  smoke     Commands of the smoke app
  stat      Show Task storage statistics; with --remote, show the connection, request, Resident and Fabric snapshot of running processes
  task      Inspect and control Tasks in the shared Task storage
  help      Print this message or the help of the given subcommand(s)

Options:
      --json          Write the result as one JSON document to stdout; errors on stderr are JSON too
      --color <WHEN>  Colors: auto colors terminals only and honors NO_COLOR and CLICOLOR_FORCE [default: auto] [possible values: auto, always, never]
      --env <NAME>    Configuration environment, same as KXED_ENV
  -v, --verbose...    Log level on stderr: -v is info, -vv is debug
  -h, --help          Print help
  -V, --version       Print version
```

范围在解析期拒绝，不启动 plugin（退出 64）；名字写错的过滤条件列出可选名字（退出 64）：

```text
$ kxed-smoke task dead list --limit 9999
error: invalid value '9999' for '--limit <LIMIT>': must be in 1..=256

$ kxed-smoke task list --name Setle
error: no Task is named Setle; declared: Settle, kxed.event.durable
```

只有一个结果的命令输出键值，`--json` 是带键的对象：

```text
$ kxed-smoke task cancel 225e8786aee24eabbfc3bc7a5c96426a
id         225e8786aee24eabbfc3bc7a5c96426a
cancelled  true
status     cancelled

$ kxed-smoke cron run smoke-new-year --json
{
  "schedule": "7de15acddd2461d4e5a17d583f8179f1",
  "task_id": "9ea53855341a48e39937aff9a146b8c3"
}
```

`task dead retry`：重投成功退出 0；同一个 id 再重投时它已不是死信，结果照常写到 stdout，命令退出 1：

```text
$ kxed-smoke task dead retry ced78c21cf3647509e70703cda22007b
OLD_ID                            NEW_ID                            ERROR
ced78c21cf3647509e70703cda22007b  3337a8482e7740688b3d257f3b607296  -

$ kxed-smoke task dead retry ced78c21cf3647509e70703cda22007b
OLD_ID                            NEW_ID  ERROR
ced78c21cf3647509e70703cda22007b  -       Task instance was not found
```

执行一条 owner plugin 没注册的命令（退出 64）：

```text
$ kxed-smoke probe ping
error: unrecognized subcommand 'probe'

  tip: a similar subcommand exists: 'routes'

Usage: kxed-smoke [OPTIONS] [COMMAND]

For more information, try '--help'.

note: "probe ping" belongs to ProbePlugin, which this app does not register
```

`about`（节选）：

```text
app_version        unknown
kxed_version       0.1.0
panic              unwind
environment        local
features           testing
plugins            PresencePlugin, EventPlugin, ResidentPlugin, TaskPlugin, RuntimeViewPlugin, MailboxPlugin, TransportPlugin
task_storage       sqlite
capabilities       public_connections, task_execution, task_scheduling
http               127.0.0.1:8080
fabric_cluster_id  kxed
fabric_seeds       0
```

`routes`：

```text
METHOD  PATH                         KIND  SOURCE  LISTENER
GET     /healthz                     http  kxed    http
GET     /hi                          http  app     http
GET     /metrics                     http  kxed    http
GET     /readyz                      http  kxed    http
POST    /smoke/events/{order}        http  app     http
GET     /smoke/ledger                http  app     http
POST    /smoke/ledger/{state}        http  app     http
POST    /smoke/settle/{order}        http  app     http
POST    /smoke/settle/{order}/later  http  app     http
GET     /smoke/ws                    ws    app     http
```

`config check`（前 4 行，退出 0）：

```text
config check: PASS
environment: local
cluster_consistent: audit.actor_id_type 51585096dc3dbdaf
cluster_consistent: audit.actor_id_length 67df4d5f39fcba92
```

`KXED__SMOKE__TOKEN=hunter2 kxed-smoke config show smoke`：

```text
KEY          VALUE
smoke.token  <redacted>
```

`event list`：

```text
EVENT    SUBSCRIBER                                 DELIVERY       DURABLE_NAME     SOURCE
Settled  kxed_smoke::ledger::count_once             once           -                kxed_smoke::ledger::Settled
Settled  kxed_smoke::ledger::observe_durably        durable        observe_durably  kxed_smoke::ledger::Settled
Settled  kxed_smoke::ledger::observe_every_process  every_process  -                kxed_smoke::ledger::Settled
```

`task list`：

```text
NAME                MODE    QUEUE    VERSION  SCHEDULED  QUEUED  RUNNING  WAITING  UNFINISHED
Settle              normal  default  1        1          0       0        0        1
kxed.event.durable  normal  default  1        0          0       0        0        0
```

`task dead list --json`：

```json
{
  "items": [
    {
      "code": "app_error",
      "dead_at_ms": 1791722318992,
      "id": "0387d96a181a46c4ada4f223c71714b5",
      "message": "Task failed: ledger is closed for order 9",
      "name": "Settle"
    }
  ],
  "next": null
}
```

`cron list`：

```text
ID                                NAME            TASK    EXPRESSION     NEXT_DUE
7de15acddd2461d4e5a17d583f8179f1  smoke-new-year  Settle  0 0 0 1 1 * *  2027-01-01T00:00:00Z
```

`stat`：

```text
storage_backend     sqlite
tasks_unfinished    1
tasks_scheduled     1
tasks_queued        0
tasks_running       0
tasks_waiting       0
dead_letters        1
cron_schedules      1
cron_next_due       2027-01-01T00:00:00Z
cron_next_schedule  Settle/smoke-new-year
```

`stat --remote`（不带值，从 `server.addr_file` 找到服务进程，退出 0）。一个节点也是表：

```text
NODE             PID    VERSION  UPTIME_S  HTTP_IN_FLIGHT  CONN_OPEN  ONLINE_LOCAL  ONLINE_CLUSTER  RESIDENTS  MAILBOX  TASK_QUEUE  FABRIC_LIVE
127.0.0.1:59531  12315  unknown  2         0               0          0             0               0          0        0           1
```

`stat --remote 127.0.0.1:59531 --remote 127.0.0.1:1`（一个节点不可达，退出 69，原因写在那一行）：

```text
NODE             PID                                                      VERSION  UPTIME_S  HTTP_IN_FLIGHT  CONN_OPEN  ONLINE_LOCAL  ONLINE_CLUSTER  RESIDENTS  MAILBOX  TASK_QUEUE  FABRIC_LIVE
127.0.0.1:59531  12315                                                    unknown  2         0               0          0             0               0          0        0           1
127.0.0.1:1      ERROR: cannot connect: Connection refused (os error 61)  -        -         -               -          -             -               -          -        -           -
TOTAL            -                                                        unknown  -         0               0          0             0               0          0        0           1
```

同一条命令加 `--json`（`nodes[0].stat` 是完整的 `/stat` 文档，这里省略）：

```json
{
  "nodes": [
    { "error": null, "node": "127.0.0.1:59531", "stat": { "process": { "pid": 12315 } } },
    { "error": "cannot connect: Connection refused (os error 61)", "node": "127.0.0.1:1", "stat": null }
  ],
  "total": {
    "conn_open": 0, "fabric_live": [1], "http_in_flight": 0, "mailbox": 0, "nodes": 2,
    "online_cluster": [0], "online_local": 0, "reachable": 1, "residents": 0, "task_queue": 0,
    "versions": ["unknown"]
  }
}
```

不设 `server.addr_file` 也没配 `server.management.bind` 时，`stat --remote` 输出 `error: server.management.bind is not set; pass --remote <HOST:PORT>`。

终端确认（伪终端）：

```text
$ kxed-smoke task dead purge --all
Run "task dead purge --all" in environment "local"? [y/N] n
Cancelled.
```

`kxed-fly-tenant` 的 `fly totp import`：密钥经管道传入，不带 `--force`，退出 0；stdin 为空时退出 64：

```text
$ echo JBSWY3DPEHPK3PXP | kxed-fly-tenant fly totp import alice --json
{
  "imported": true,
  "user": 1
}

$ kxed-fly-tenant fly totp import alice </dev/null
error: stdin is empty; pipe the base32 TOTP secret
```

`kxed-fly-tenant config show --all` 里显示为 `<redacted>` 的键共 8 个：`auth.jwt.keys`、`auth.jwt.secret`、`database.url`、`fabric.psk`、`fabric.psk_accept`、`fly_tenant.seed_password`、`fly_tenant.totp_key`、`tasks.storage.url`；`auth.password.max_*` 与 `security.cors.allow_credentials` 这类数字与布尔照常显示。

## 最终提交树上的复跑

在 `d76600d7`（树与 `40f4b1b5` 只差本记录与索引）上运行，全部 PASS：

| 项 | 结果 |
| --- | --- |
| `cargo nextest run --locked -p kxed-smoke --all-features` | PASS，28 个 |
| `cargo nextest run --locked -p kxed --all-features --test cli_command --test command_conflict` | PASS，3 个 |
| `cargo xtask gate --only smoke-build`、`--only cluster-smokes` | PASS |
| `cargo xtask gate --only advisory`、`--only fuzz-check` | PASS |
| `cargo xtask release --only package`、`--only deploy-template` | PASS |
| `services rounds --sql pg` 的 task-sql、session-sql、auth、fly、session、search-db | PASS，task-sql 349 个 |
| `services rounds --sql mysql` 的 task-sql、session-sql、auth、fly | PASS，task-sql 343 个 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| 完整 `cargo xtask gate`（workspace 全量 nextest、browser-check、browser-test、browser-bundle、browser-regression） | UNKNOWN | 本轮按定向项运行；Livecell 的 browser runtime 没有改动 |
| `plugins/livecell/engine` 的 `vp test` | SKIP | engine 目录没有改动 |
| `cargo xtask release` 的 rustdoc、compose、perf-smoke | UNKNOWN | 没有运行 |
| TiDB 轮次、task-sql-pause、task-sql-clock、task-sql-blackhole、search-sync、cache、upload-s3 | UNKNOWN | 没有运行 |
| Redis Cluster 下 `session stat` 的 `scan_cluster` 分支 | UNKNOWN | 本机没有 Redis Cluster 轮次 |
| `cargo xtask reliability`、bench、AWS | UNKNOWN | 需要 Linux 与多机环境 |
| 各提交单独检出后的测试、clippy 与默认 feature check | UNKNOWN | 逐提交只运行 all-features check 与 docs-check |
| release 构建下 slow poll 警告是否出现 | UNKNOWN | 只在 debug 构建上确认警告消失 |
| `/stat?cluster=1` 在真实并发请求下返回 429 | UNKNOWN | 只有持有许可后直接调用 handler 的单测，没有用两个并发 HTTP 请求触发 |
