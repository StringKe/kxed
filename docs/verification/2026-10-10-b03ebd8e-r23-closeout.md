# 2026-10-10 本机 b03ebd8e 第 23 轮收口定向验证

本记录收录第 23 轮改动的定向验证：owner plugin 未注册的配置段在预检与 start 中以 `ConfigError::UnregisteredOwners` 失败（`App::check` 或 `App::provide_with` 读过即算应用自用），公网暴露缺项合成一条错误，`Router` 重复的 HTTP 方法路由改为启动错误，`#[on]` 只写上下文参数时宏报错，`LivecellAppCtx::call` 日志只记错误码与失败分类，`PluginError` 的 `From<DbErr>` 与 `From<SearchError>`，Fly 的 `From<StoreError> for RecordError`，`#[derive(ConfigSection)]` 的 `check` 接受 `Result<(), E: Display>`，`AppCtxPresence::is_online` 接受 `impl Into<Uid>`，durable 投递容量只计长度，`#[handles]` 超限与只解码一次的用例，`#[kxed::main]` 收尾上限的行为测试，以及 Redis `integrity.rs` 改为保留期 1ms 加 `until_async`。

| 项 | 结论 |
| --- | --- |
| 编译与静态检查 | fmt、两组 `cargo check --workspace --all-targets`、受影响包 all-features clippy、code-shape、manifest-check、docs-check PASS |
| 测试 | 全 workspace all-features nextest 5,260 个，首轮 2 个 FAIL，修正后复跑受影响的 45 个 PASS；`kxed-plugin-seaorm` 的 README doctest PASS；xtask 454 个 PASS |
| gate 单步 | fuzz-check（含 nightly 编译）、examples、guide-check PASS |
| 真实库轮次 | task-kv（redis）PASS；task-kv（valkey）首轮 1 个 FAIL，复跑 PASS，见下文，原因未定位，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#缺少运行记录的验证项) |
| `UnregisteredOwners` 在示例与部署配置上的启动 | UNKNOWN；已跟踪的示例与部署配置静态核对为每个 section 都有已注册的 owner 或由应用自己读，但这条新的 fail-closed 启动路径没有经 cluster-smokes 与 deploy 运行时 smoke 运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#缺少运行记录的验证项) |
| 未运行 | 完整 gate、doctest 全量、perf-smoke、bench-gate、AWS、reliability、fuzz run 与 replay、TiDB 与其余真实库轮次、deploy 运行时 smoke；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `b03ebd8e`；验证在提交前的工作区上运行，包括「复核修正后」各步，之后没有再改代码，第 23 轮代码改动全部在该提交；同步的文档随 `48b9c444` 入库 |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143 |
| 服务 | 仓库根 `compose.yaml` 的 task-redis、task-valkey；轮次结束后停掉 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo fmt --all` | PASS | |
| `cargo check --locked --workspace --all-targets` | PASS | |
| `cargo check --locked --workspace --all-targets --all-features`（`target/all-features`） | PASS | |
| `cargo clippy --locked --all-targets --all-features -p <受影响包> -- -D warnings` | PASS | kxed-core、kxed、kxed-macros、kxed-task、kxed-presence、kxed-plugin-livecell、kxed-livecell-fly、kxed-plugin-search、kxed-plugin-seaorm 与 fly-tenant、search、resident-sql 三个示例 |
| `cargo nextest run --locked --no-fail-fast --workspace --exclude xtask --all-targets --all-features` | FAIL -> PASS | 5,260 个，290 个 skipped，2 个 FAIL：`macro_ui` 的 `config_section_derive.stderr` 随 `check` 放宽而变化；`fly::call_failure` 的日志用例在订阅期间构造 `AppErr::internal`，抓到的是 `AppErr` 自身的 error 日志，改为订阅前构造 |
| `TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui` | PASS | 只有 `config_section_derive.stderr` 改变：签名文案改为 `Result<(), E>` 与 `E: Display`，返回 `Result<(), ()>` 的用例首行为 `` `()` doesn't implement `std::fmt::Display` ``；手写的 `on_context_only.stderr` 与实际输出一致 |
| `cargo nextest run --locked --all-features -p kxed -p kxed-plugin-livecell -E <macro_ui、fly::call_failure、app::config_check、config_section_derive、serve_check>` | PASS | 45 个 |
| `cargo test --locked --doc --all-features -p kxed-plugin-seaorm` | PASS | 2 个，1 个 ignored；含 README 新增的 handler 取连接示例 |
| `cargo test --locked -p xtask` | PASS | 454 个 |
| `cargo xtask code-shape` | FAIL -> PASS | 首轮 `crates/kxed/src/app/config_check_tests.rs` 351 行，`UnregisteredOwners` 的用例按主题拆到 `unregistered_owner_tests.rs` 后 4,074 个代码文件 PASS |
| `cargo xtask gate --only manifest-check` | PASS | |
| `cargo xtask docs-check` | PASS | 22 条规则 |
| `cargo xtask gate --only fuzz-check` | PASS | nightly 编译 fuzz workspace |
| `cargo xtask gate --only examples-and-guides` | PASS | examples 27s，guide-check 215s |
| `cargo xtask services rounds --kv redis --only task-kv` | PASS | 100 个，含 `integrity::` 的保留期改写 |
| `cargo xtask services rounds --kv valkey --only task-kv` | FAIL -> PASS | 首轮 `cron_named::reconciliation_pages_through_many_plans_and_respects_generations` 在 `retire_undeclared_app_crons(.., 2)` 处返回 `CronCommitUnknown`（Valkey 命令 `Unavailable`），本轮没有改动该路径；复跑 100 个全部 PASS |
| 复核修正后 `cargo clippy --locked --all-targets --all-features -p kxed-core -p kxed -- -D warnings` | PASS | `unregistered_owner_sections` 改为返回 `Result`，`contains` 的错误向上传 |
| 复核修正后 `cargo nextest run --locked --all-features -p kxed-core -p kxed -E <config::check、app::、presence_queries、config_section_derive>` | PASS | 54 个，含新增的 `provide_with` 读过即算应用自用与 `is_online` 的 `&str`、`String` 写法 |
| 复核修正后 `cargo test --locked -p xtask`、`cargo xtask code-shape`、`gate --only docs-check`、`gate --only guide-check` | PASS | xtask 454 个；docs-check 22 条规则；guide-check 107s |

## 命令

```bash
cargo fmt --all
cargo check --locked --workspace --all-targets
CARGO_TARGET_DIR=target/all-features cargo check --locked --workspace --all-targets --all-features
CARGO_TARGET_DIR=target/all-features cargo clippy --locked --all-targets --all-features -p kxed-core -p kxed -p kxed-macros -p kxed-task -p kxed-plugin-livecell -p kxed-livecell-fly -p kxed-plugin-search -p kxed-plugin-seaorm -p kxed-presence -p kxed-example-fly-tenant -p kxed-example-search -p kxed-example-resident-sql -- -D warnings
CARGO_TARGET_DIR=target/all-features cargo nextest run --locked --no-fail-fast --workspace --exclude xtask --all-targets --all-features
TRYBUILD=overwrite CARGO_TARGET_DIR=target/all-features cargo test --locked -p kxed --all-features --test macro_ui
CARGO_TARGET_DIR=target/all-features cargo test --locked --doc --all-features -p kxed-plugin-seaorm
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask gate --only manifest-check
cargo xtask docs-check
cargo xtask gate --only fuzz-check
cargo xtask gate --only examples-and-guides
cargo xtask services rounds --kv redis --only task-kv
cargo xtask services rounds --kv valkey --only task-kv
```
