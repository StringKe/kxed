# kxed-ledger

用整数金额记录借贷、预留、确认和撤销。同步引擎不执行 I/O，持久化由存储层处理。

| 要做什么 | 入口 | 由谁保留状态 |
| --- | --- | --- |
| 在测试或自有状态机里执行一批转账 | `LedgerEngine::create_accounts`、`create_transfers`、`trial_balance` | 调用方处理返回的 `CommittedBatch` 并负责持久化 |
| 从 HTTP、Task 或 Resident 访问多个账本组 | 注册 `LedgerPlugin::new()`，通过 `ctx.ledger()?` 获取 `LedgerService` | 每个 `group_id` 独立恢复和提交，后端可选内存、WAL 或 SQL |
| 暂存同一场会话内多次划转，结束后统一结算 | `SessionLedger` 的 `buy_in`、`transfer`、`checkpoint` 和 `settle` | 会话在内存中运行，生成的结算流水需要另行提交到主账本 |

独立使用时依赖 `kxed-ledger`，SQL 后端的包特性为 `storage-sql`。使用主包时启用 `ledger`，从 `kxed::plugins::ledger` 导入。SQL 存储还需要 `ledger-sql`，以及 `seaorm-sqlite` 或 `seaorm-postgres`。

一次调用可能包含多条业务结果。先处理调用错误，再逐笔核对有效金额与幂等命中。遇到提交结果未知时，保留原始单号，按[结果与恢复](../plugins/docs/LEDGER.md#如何判断一批转账的结果)核对。

[记账教程](../../docs/guide/27-ledger.md) · [存储与结算规则](../plugins/docs/LEDGER.md) · [集群示例](../../examples/consensus-ledger/README.md)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
