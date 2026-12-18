---
description: kxed 门禁纪律、真实库轮次触发与证据词汇
---
代码或可执行配置改动后、完成声明前至少运行 `cargo test --locked -p xtask` 与 `cargo xtask code-shape`。

文档核对按[写作手册](../../docs/maintainers/WRITING.md#验证)选择严格检查、教程、doctest 或首页消费者。工具命令和缓存说明见[工具链参考](../references/toolchain.md)。

## 门禁纪律

- [推送规则](../../AGENTS.md)按待推提交划分范围。纯文档推送的钩子只跑 `cargo xtask docs-check --strict-prose`。其他推往 `main` 的更新由钩子执行 `cargo xtask ci-fast`，提交方另跑受影响用例。
- 完整门禁入口为 `cargo xtask gate`，步骤见[本地门禁](../../CONTRIBUTING.md#本地门禁)与 `tools/xtask/src/gate/`。发布 crate 或改部署配置另跑 `cargo xtask release`。发版前在 Linux 跑 `cargo xtask reliability`。全量收尾跑 `cargo xtask verify-all`。
- 首个失败处停止。修复后从失败步骤继续，完整门禁用 `cargo xtask gate --from <step>`，推前快检用 `cargo xtask ci-fast --from <step>`，禁止从头重跑。局部修改先跑对应检查与行为测试，完整 Clippy 和测试留到最终接线时跑一次。
- 复用唯一根 `target/`（`fuzz/target`、`target/loom` 和纯文档钩子固定使用的 `target/docs-check` 等独立构建目录除外），不为临时实验或 worktree 新建 `CARGO_TARGET_DIR`，不改 debug profile。
- 改根 `Cargo.lock` 须同步 `cargo xtask fuzz lock` 并提交 `fuzz/Cargo.lock`。
- `advisory` 审计根锁、`fuzz/Cargo.lock` 与 `third_party/` 合成锁，漏洞、unsound 与 yanked 让步骤失败，unmaintained 只打印；严禁加 ignore；上游补丁版本有 advisory 时升级上游并删补丁。

## 额外触发

- 部署变化走 `deploy-verify` skill；性能或 Fabric 变化走 `bench-gate` skill。
- 真实库轮次统一走 `cargo xtask services rounds`（轮次与过滤以 `tools/xtask/src/services/commands.rs` 及 `CONTRIBUTING.md` 为准，收口用 `--affected <rev> --list` 筛选；手工调试仅在子 shell `eval "$(cargo xtask services env ...)"`）：
  - Task SQL 变化：`--sql <pg|mysql|tidb>` 跑 `task-sql`、`task-sql-pause`、`task-sql-clock`、`task-sql-blackhole`。
  - Redis/Valkey 适配器变化：`--kv redis` 与 `--kv valkey`（仅用本轮新建专用容器）。
  - Session SQL 变化：`--sql <pg|mysql|tidb> --only session-sql`；Livecell S3 上传变化：`--s3 rustfs --only upload-s3`。

## 证据

`PASS`（已测通过）、`FAIL`（已测失败）、`SKIP`（不适用）、`UNKNOWN`（缺运行证据，不算通过）；部分失败须分别报告，历史结果不证明当前 HEAD。
