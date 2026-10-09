# 2026-10-09 本机 2e23ac7e 结构重构门禁与真实库轮次

本记录收录结构重构（facade 按主题模块导出、CBOR 业务载荷、`#[kxed::main]`、Submit builder、失败分类与重试档位、derive `ConfigSection`）收尾时的本地门禁与真实库轮次。存储载荷与 `RetryPolicy` 的形状变了，所以 Task 的 SQL 与 KV 后端、Session SQL store 各跑一轮。

| 项 | 结论 |
| --- | --- |
| `cargo xtask gate` 全部步骤 | PASS |
| 真实库轮次 | task-sql（pg、mysql）、task-kv（redis、valkey）、cache（redis、valkey）、session-sql（pg）PASS |
| 未运行 | `perf-smoke`、`reliability`、AWS 多机、长 fuzz、TiDB 与 task-sql 的 pause、clock、blackhole 轮次；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `2e23ac7e`；`test` 步运行在 `4606357a`，`2e23ac7e` 只改了一处 rustdoc 示例，由 doctest 步覆盖 |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143，cargo-audit 0.22.2 |
| 服务 | 仓库根 `compose.yaml` 的 pg、mysql、`task-redis`、`task-valkey`；轮次结束后停掉 |

## 门禁

gate 在 `clippy` 之后两次失败，修复后用 `--from` 续跑：`test` 失败由 `4606357a` 修复（wire golden 与 Event 帧预检用例），`doctest` 失败由 `2e23ac7e` 修复。

| 步骤 | 结果 | 耗时 |
| --- | --- | --- |
| msrv | PASS | 0s |
| fmt、code-shape、manifest-check、fuzz-check | PASS | 共 3s |
| docs-check | PASS，21 条规则 | 18s |
| advisory | PASS，三份锁都没有 advisory | 13s |
| xtask-test | PASS，440 个 | 5s |
| clippy、test-build | PASS | 23s、110s |
| test | PASS，5,218 个，288 个 skipped | 133s |
| doctest | PASS | 33s |
| examples-and-guides | PASS（examples 28s，guide-check 244s） | 244s |
| browser-check、browser-test、browser-bundle、browser-assets-clean | PASS | 9s |
| smoke-build、cluster-smokes | PASS | 138s、26s |
| browser-regression | PASS | 36s |

## 真实库轮次

| 轮次 | 后端 | 结果 | 用例 |
| --- | --- | --- | --- |
| task-sql | PostgreSQL | PASS | 331 个，56.4 秒 |
| task-sql | MySQL | PASS | 325 个，52.4 秒 |
| task-kv | Redis | PASS | `storage_redis` 100 个，286.5 秒 |
| task-kv | Valkey | PASS | `storage_redis` 100 个，291.5 秒 |
| cache | Redis、Valkey | PASS | lib 41 个加 `tests/redis` 12 个，各约 12 秒 |
| session-sql | PostgreSQL | PASS | 两个独立 store 实例共用一张表，11.2 秒 |

task-kv 的 `reply_pairing::fred_replies_stay_paired_through_pause_kill_restart_and_blackhole` 依赖 `kxed-test-netfilter:local`。本机这一镜像在轮次运行期间被外部清理过两次，用例因 `No such image` 失败；重新构建镜像后，redis 与 valkey 两轮各重跑一次，结果 PASS，上表是重跑结果。

## 命令

```bash
cargo xtask gate
cargo xtask gate --from doctest
docker compose --profile tools build netfilter valkey-faketime postgres-faketime mysql-faketime
cargo xtask services rounds --sql pg --only task-sql
cargo xtask services rounds --sql mysql --only task-sql
cargo xtask services rounds --sql pg --only session-sql
cargo xtask services rounds --kv redis
cargo xtask services rounds --kv valkey
cargo xtask services rounds --kv valkey --only task-kv
docker compose --profile task stop task-redis task-valkey
```
