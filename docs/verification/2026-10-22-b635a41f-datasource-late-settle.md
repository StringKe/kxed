# 2026-10-22 本机 b635a41f Task 数据源分区里旧 owner 迟到送达的结算

`kxed-task-orchestrator --datasource-partition`（[T-DS](../RELIABILITY.md#t-ds-task-数据源分区)）新增第 9 条：Redis 与 Valkey 上，进程 2 在切断期间写进连接的 `finish` 脚本调用在恢复后送达服务器，`MONITOR` 看到它带着进程 2 的旧租约，终态仍是接管方写下的值。Redis 两次、Valkey 一次全部 PASS，没有修改框架代码。

| 项 | 结论 |
| --- | --- |
| T-DS 第 1 至 9 条（Redis） | PASS，2/2；修正前的首次运行见下文「首次运行」 |
| T-DS 第 1 至 9 条（Valkey） | PASS，1/1 |
| 编译与单测 | PASS |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 运行在 `b635a41f` 加本次改动的工作区上，改动提交后的第一个提交即本记录所在提交 |
| 宿主 | macOS 27.0.1，Apple M5 Max，arm64，18 核，128 GiB；OrbStack；其他会话同时占用 CPU，开跑时 VM 1 分钟负载 8.0 至 10.4 |
| 控制容器 | `kxed-bench-controller:local`（rustc 1.98.1，aarch64-unknown-linux-gnu）；`--privileged --network host --pid host`，挂载 `/var/run/docker.sock` |
| binary | 控制镜像里 `cargo build --locked --release -p kxed-bench --bin kxed-task-orchestrator`，源码只读挂载，`CARGO_TARGET_DIR` 为 docker volume `kxed-linux-target`；`kxed-task-orchestrator` SHA-256 `30b79680b6243f14a9e9e4b6f88fdbcd881f4a1eeaf6b98754f4076c3ab519a2` |
| docker 放置实例 | 3 个实例容器使用控制镜像，bridge 网络 `kxed-bench-lan`（172.29.77.0/24），从 cpuset 1 起各绑 1 个 CPU；进程 2 是 172.29.77.12 |
| netfilter 镜像 | `kxed-test-netfilter:local` |
| 数据源 | 根 `compose.yaml` 的 `task-redis`（redis 8.10.1-alpine，AOF `always`）与 `task-valkey`（valkey 9.0.4-alpine，AOF `always`），以 `docker network connect --ip` 接入 `kxed-bench-lan`，分到 172.29.77.253 与 .254；运行后断开并按服务名 `docker compose --profile task stop` |

控制容器里的变量：

```bash
MALLOC_ARENA_MAX=2
KXED_BENCH_LAUNCHER=docker KXED_BENCH_DOCKER_IMAGE=kxed-bench-controller:local
KXED_BENCH_DOCKER_NETWORK=kxed-bench-lan KXED_BENCH_DOCKER_SUBNET=172.29.77.0/24
KXED_BENCH_DOCKER_CPU_BASE=1 KXED_BENCH_DOCKER_BINARY_DIR=/target/release
KXED_BENCH_DOCKER_VOLUMES=kxed-linux-target:/target:ro,kxed-bench-shared:/shared
KXED_BENCH_SHARED_DIR=/shared/b4i
KXED_BENCH_DOCKER_NETFILTER_IMAGE=kxed-test-netfilter:local
KXED_BENCH_TASK_DATABASE_URL=<redis:// 或 valkey:// 加密码，主机为 172.29.77.253 或 .254>
/target/release/kxed-task-orchestrator --datasource-partition
```

## 负载规模

三个 App，`tasks.storage.lease_duration` 3s；进程 2 提交 8 个持有 6s 并写账本的 Task 与 8 个持有 1.5s、不写账本的 Task。Redis 与 Valkey 上进程 2 的 `tasks.storage.connect_timeout` 为 30s，另两个进程保持默认 5s。迟到送达的等待上限为恢复后 40s。

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo check --locked -p kxed-bench --bin kxed-task-orchestrator --tests` | PASS | |
| `cargo test --locked -p kxed-bench --bin kxed-task-orchestrator` | PASS | 13 个，含 `MONITOR` 行解析 1 个 |
| `cargo xtask code-shape`、`cargo xtask docs-check` | PASS | |
| `--datasource-partition`（redis，第 1 次） | PASS | 19:46:09 至 19:46:24（UTC），15s |
| `--datasource-partition`（valkey） | PASS | 19:48:28 至 19:48:46（UTC），18s |
| `--datasource-partition`（redis，第 2 次） | PASS | 19:48:50 至 19:49:05（UTC），15s |

| 运行 | 切断期间返回的 Task（`late_finishes`） | 恢复后送达的迟到结算（`late_finish_deliveries`） | 第一条送达距恢复 | 被接管（`stranded`） | 切断时长 | 最大撤销滞后 | 最小接管间隔 | 进程 2 存储错误（renew、finish、release） |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| redis 第 1 次 | 4 | 4 | 120ms | 3 | 9075ms | 2830ms | 56.0ms | 10、4、7 |
| valkey | 1 | 1 | 236ms | 3 | 9096ms | 2781ms | 64.7ms | 7、1、4 |
| redis 第 2 次 | 5 | 5 | 125ms | 3 | 9073ms | 2834ms | 57.6ms | 11、5、8 |

三次运行里，切断期间在进程 2 上返回的 Task 各有一条 `finish` 调用在恢复后送达，送达数等于这类 Task 数。进程 2 的 `finish` 存储错误数也等于这个数：客户端在调用期限到期时按失败放弃，命令仍留在 TCP 发送队列里，恢复后由内核重传送达。送达的命令带进程 2 的旧租约（`generation` 1、进程 2 的 owner）；之后重读的终态仍是接管方的 pid 与更大的 attempt，与恢复前读到的相同，租约条件挡下了这次结算。

redis 第 1 次的第一条送达（结果字节已截断）：

```text
"EVALSHA" "d52eefb7906b704e3959f8460c207f9bcb5e749c" "1" "kxed:task:{kxed-bench-944b9445-168f-4c94-bda4-b1a9c042971c}" "finish" "{\"followers\":[],\"lease\":{\"generation\":\"1\",\"id\":\"e895282eac644a70a85aed9a2a31db8d\",\"incarnation\":\"eb9853d1ea0d412aa5f49f6943551b47\",\"owner\":\"49c2da1c8a7e4744a658b35b6b267496\"},\"nonce\":\"eb4a2142a90b4db4\",\"retention\":\"300000\",\"state\":6}" ...
```

## 首次运行

首次运行（19:35:38 UTC 开跑）时三个进程都用默认 `connect_timeout`（5s），恢复后 40s 内没有看到送达，第 9 条按 harness 失败退出，退出码 1。进程 2 的日志在切断后约 5.3s 出现 `Connection timed out`（os error 110）：Linux 上 Fred 连接的 `TCP_USER_TIMEOUT` 取 `connect_timeout`，未确认的数据超过 5s 后内核中止连接，切断约 9s，命令没有机会送达。于是只把进程 2 的 `connect_timeout` 设为 30s，其余判据与时序不变，之后三次运行全部 PASS。默认配置下切断超过 `connect_timeout` 时迟到结算不会送达，这正是 T-DS 原有运行覆盖的情形。

## 限制

| 项 | 状态 | 原因 |
| --- | --- | --- |
| PostgreSQL、MySQL 与 TiDB 上的第 9 条 | SKIP | SQL 终态提交先 BEGIN 往返再发 UPDATE，切断期间的结算停在开事务处，UPDATE 不会在途；第 9 条只在 Redis 与 Valkey 上判定，理由见 [T-DS](../RELIABILITY.md#t-ds-task-数据源分区) |
| PostgreSQL、MySQL 与 TiDB 上的 T-DS 第 1 至 8 条 | SKIP | 本次改动不改变 SQL 后端走的分支：不开 `MONITOR`、不改 `connect_timeout`，恢复后仍等一个租期再重读 |
| 完整 gate、真实库轮次 | SKIP | 只改 `benchmark/` 与文档，`cargo xtask services rounds --affected b635a41f --list` 没有选中轮次 |
