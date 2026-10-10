# 2026-10-10 本机第 25 轮收口定向验证

本记录收录第 25 轮改动的定向验证：新增 `AppErr::after_side_effect` 与 `AfterSideEffect`，`#[task]` 单参数 `Result<O>` 别名取别名里的错误类型，Map 与 MapReduce 上 `dead_letter` 的编译报错改写，`#[dispatch]` 首参可写 `_`，`kxed::limits` 导出 `MAX_RESIDENT_MESSAGE_BYTES`，`#[kxed::main]` 对早于 2026-01-01 的 `SOURCE_DATE_EPOCH` 改取编译时刻、启动 info 写出 `App::cron` 代次、持久模式下亚分钟 `App::cron` 沿用 `CatchUp` 时启动 warn，broadcast 在 Fabric admit 阶段整帧被拒时计入 `kxed_topic_partial_busy_total`，`build_generation` 进程级用例、durable 投递错误截断、`CronReconcileError` 故障注入与死信 `failure` 各结局的用例，`security.trusted_proxy.policy` 移出部署通用模板、Dockerfile 模板目录改为 `/etc/kxed` 与 `/var/lib/kxed`，`compose-contract` 单独校验 n1 通用模板，docs-check 的已删除名扫描覆盖 UPGRADING 改后块，以及 SPEC、CONFIGURATION、教程、KNOWN-ISSUES 的同步。

| 项 | 结论 |
| --- | --- |
| 编译与静态检查 | fmt、两组 `cargo check --workspace --all-targets`、受影响包 all-features clippy、code-shape、manifest-check、docs-check PASS |
| 测试 | 受影响包 all-features nextest 2,241 个 PASS；macro_ui 20 个 PASS，快照只有 `task_dead_letter.stderr` 的新文案；doctest（kxed-core、kxed、kxed-task）PASS；xtask 首轮 1 个 FAIL、修正后 458 个 PASS |
| gate 单步 | fuzz-check（含 nightly 编译）、examples、guide-check、smoke-build、cluster-smokes PASS |
| 部署静态检查 | release `compose` PASS；release `deploy-static` 在 systemd 容器检查处因本机 Docker 磁盘写满 FAIL；不用容器直接运行 `tests/deploy/static.sh`，除 systemd 与 nginx 两项 SKIP 外全部 PASS，含 12 个 overlay 的 kubeconform、yamllint 与 Caddyfile |
| 真实库轮次 | task-sql（pg 333 个、mysql 327 个）PASS，含新增 `dead_letter_failure` 与 `faults::cron` 用例；task-kv SKIP |
| 未运行 | 完整 gate、perf-smoke、bench-gate、AWS、reliability、fuzz run 与 replay、TiDB 与其余真实库轮次、deploy 运行时 smoke；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `a707ba39` 与 `dcbd769e`（第 25 轮的部署与代码提交）；验证在提交前的工作区上运行，与这两个提交的代码一致 |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143，promtool 3.5.0（mise） |
| 服务 | 仓库根 `compose.yaml` 的 pg、mysql；轮次结束后停掉 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all`、`cargo fmt --all --check` | PASS | |
| `cargo check --locked --workspace --all-targets` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features`（`target/all-features`） | PASS | |
| `cargo clippy --locked --all-targets --all-features -p <受影响包> -- -D warnings` | PASS | kxed、kxed-core、kxed-fabric、kxed-macros、kxed-task、full-backend 示例、xtask |
| `TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui` | PASS | 20 个 compile_fail；覆写后快照与工作区一致，只有 `task_dead_letter.stderr` 换成「去掉 dead_letter」的新文案。pass 用例（`dispatch_attributes.rs` 的 `_` 首参、`task_strategy.rs` 的别名）是 macro_ui 二进制的模块，由下一行 nextest 编译运行 |
| `cargo nextest run --locked --no-fail-fast --all-targets --all-features -p <受影响包>` | PASS | 2,241 个 PASS，146 个 skipped；含 `build_generation`、`a_failure_longer_than_the_field_limit_is_clipped`、`counted_topic_fanout_rejected_before_fanout_counts_missed_peers`、`each_dead_letter_outcome_reports_its_failure_code_and_message`（SQLite）与 `a_failed_reconciliation_reports_the_schedules_it_already_cancelled` |
| `cargo test --locked --doc --all-features -p kxed-core -p kxed -p kxed-task` | PASS | 含 `side_effect.rs` 的两个示例 |
| `cargo test --locked -p xtask` | FAIL -> PASS | 首轮 guide 解析失败：`02-http.md` 新增代码块前一段含反引号路径式文本，被当成文件标记；把引导句拆成单独一段后 458 个 PASS |
| `cargo xtask code-shape` | PASS | 4,085 个代码文件 |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask gate --only docs-check` | FAIL -> PASS | 首轮 2 条：宏 README 引用的报错文本少了 `()` 两侧的反引号，部署 README 的 `n1/compose.yaml` 相对路径；改正后 22 条规则 PASS |
| `cargo xtask gate --only fuzz-check` | PASS | nightly 编译 fuzz workspace |
| `cargo xtask gate --only examples-and-guides` | PASS | examples 14s，guide-check 132s |
| `cargo xtask gate --only smoke-build`、`--only cluster-smokes` | PASS | default-process、livecell-cluster、task-cluster 三个 smoke |
| `cargo xtask release --only compose` | PASS | 五个拓扑合同与「n1 通用模板不带 plugin 配置」；full-stack 的 secret 可读性需要本机 image，SKIP |
| `cargo xtask release --only deploy-static` | FAIL | 未激活 promtool 时首轮拉 Docker Hub 的 prometheus 镜像鉴权失败；经 `mise exec aqua:prometheus/prometheus@3.5.0` 复跑，shellcheck、kustomize 合同（含 `deploy/k8s/template`）、4 个规则文件与 11 个规则单测、Grafana、镜像与清单检查 PASS，systemd 检查拉 ubi-init 时 OrbStack 报 `no space left on device`，其后各步没有运行；`docker system df` 显示 Build Cache 85.7GB、Volumes 117.5GB 可回收，本轮没有清理 |
| `mise exec aqua:yannh/kubeconform@0.8.0 aqua:prometheus/prometheus@3.5.0 -- bash tests/deploy/static.sh`（不设 `KXED_DEPLOY_DOCKER`） | PASS | 除容器检查外的全部步骤：EC2 环境合同 7 份、proxy 检查、容器安全与停机合同、12 个 overlay 的 kubeconform、yamllint、Caddyfile（本机 caddy）PASS；systemd-analyze 与 nginx 需要容器，SKIP，`deploy/ec2` 的 unit 与 `nginx.conf` 本轮未改 |
| `cargo xtask services rounds --sql pg --only task-sql` | PASS | 333 个 |
| `cargo xtask services rounds --sql mysql --only task-sql` | PASS | 327 个 |
| `cargo xtask services rounds --kv redis\|valkey --only task-kv` | SKIP | 本轮没有改 Task 存储与 Redis 适配器（`git diff --stat -- capabilities/task/src/storage capabilities/task/tests/storage_redis` 为空），durable Event 只把 `clipped` 改为 `pub(super)` 供用例调用 |

## 判定说明

- `#[task]` 别名错误类型记为修复而不是破坏性变化：旧版本把单参数别名的错误固定为 `AppErr`，别名错误不是 `AppErr` 的代码原本编译失败，以 `AppErr` 为错误的别名展开结果不变。
- 单参数别名 Task 的 wire 形状指纹随之变化，只影响诊断：滚动期间 `kxed_fabric_wire_shape_mismatch_peers` 非零，`KxedFabricWireShapeMismatch` 持续 30 分钟才触发。

## 命令

```bash
cargo fmt --all
cargo check --locked --workspace --all-targets
CARGO_TARGET_DIR=target/all-features cargo check --locked --workspace --all-targets --all-features
CARGO_TARGET_DIR=target/all-features cargo clippy --locked --all-targets --all-features -p kxed -p kxed-core -p kxed-fabric -p kxed-macros -p kxed-task -p kxed-example-full-backend -p xtask -- -D warnings
TRYBUILD=overwrite CARGO_TARGET_DIR=target/all-features cargo test --locked -p kxed --all-features --test macro_ui
CARGO_TARGET_DIR=target/all-features cargo nextest run --locked --no-fail-fast --all-targets --all-features -p kxed -p kxed-core -p kxed-fabric -p kxed-macros -p kxed-task -p kxed-example-full-backend
CARGO_TARGET_DIR=target/all-features cargo test --locked --doc --all-features -p kxed-core -p kxed -p kxed-task
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask gate --only manifest-check
cargo xtask gate --only docs-check
cargo xtask gate --only fuzz-check
cargo xtask gate --only examples-and-guides
cargo xtask gate --only smoke-build
cargo xtask gate --only cluster-smokes
cargo xtask release --only compose
mise exec aqua:prometheus/prometheus@3.5.0 -- cargo xtask release --only deploy-static
mise exec aqua:yannh/kubeconform@0.8.0 aqua:prometheus/prometheus@3.5.0 -- bash tests/deploy/static.sh
docker compose up -d --wait pg mysql
cargo xtask services rounds --sql pg --only task-sql
cargo xtask services rounds --sql mysql --only task-sql
docker compose stop pg mysql
```
