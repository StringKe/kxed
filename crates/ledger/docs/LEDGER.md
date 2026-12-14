# 复式账本

一笔转账同时记入借方与贷方。资金需要先冻结再结算时，先预留金额，再确认或撤销。应用接入见[账本教程](../../../docs/guide/27-ledger.md)。

## 核心能力

`LedgerEngine` 同步记账，不读写外部存储。金额用 `u128` 表示。账户分别累计借方和贷方的预留额（`debits_pending`、`credits_pending`）与入账额（`debits_posted`、`credits_posted`）。

| 需求 | 接口或标志 |
| --- | --- |
| 核对借贷是否平衡 | 按资产调用 `trial_balance`，读取 `TrialBalance.balanced` |
| 同时提交多笔转账 | 用 `LINKED` 将转账连成一组，整组成功或失败 |
| 冻结后结算 | 用 `PENDING` 预留，再用 `POST_PENDING` 确认或 `VOID_PENDING` 撤销 |
| 按可用余额转账 | 用 `BALANCING_DEBIT` 或 `BALANCING_CREDIT` 限制实际金额 |
| 处理退款或提前撤销 | `REFUND` 限制累计退款额。`VOID_OR_TOMBSTONE` 允许撤销先于原单到达 |
| 回查历史单据 | 遇到 `NeedColdLoad` 时，从持久化存储补载单据 |
| 保存流水 | `LedgerStore` 可选内存 `MemoryLedgerStore`、本地日志和快照 `LocalWalStore` 或 SQL 后端 `SqlLedgerStore` |
| 并发处理多组账本 | `LedgerService` 按 `group_id` 分组。`LedgerPlacement` 选择执行节点，`GroupCommitter` 批量提交 |
| 局内结算 | `SessionLedger` 在内存中记录划转和检查点，结束时生成净额结算流水 |

## 快速示例

启用 `kxed` 的 `ledger` 特性。下面的代码在两个账户间转账 500 个最小单位，随后检查借贷平衡。

<!-- 不编译：在启用 ledger 的应用函数内运行 -->
```rust,ignore
use kxed::plugins::ledger::{
    Account, AccountFlags, CreateAccountResult, CreateTransferResult, LedgerEngine, Transfer,
    TransferFlags,
};

let mut engine = LedgerEngine::new();
let accounts = [
    Account::new(1, 1, 100, AccountFlags::NONE),
    Account::new(2, 1, 101, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
];
let (acc_res, _) = engine.create_accounts(&accounts, 1_000);
assert_eq!(acc_res, vec![CreateAccountResult::Ok, CreateAccountResult::Ok]);

let tx = Transfer::new(10, 1, 2, 500, 1, 10, TransferFlags::NONE);
let (tx_res, _) = engine.create_transfers(&[tx], 1_001);
assert_eq!(tx_res, vec![CreateTransferResult::Ok { effective_amount: 500 }]);
assert!(engine.trial_balance(1).balanced);
```

## 插件装配与配置

在应用中注册 `LedgerPlugin::new()`，通过 `ctx.ledger()?` 获取 `Arc<LedgerService>`。使用 SQL 后端还要开启 `ledger-sql` 和对应的 `seaorm-sqlite` 或 `seaorm-postgres`。

| 配置项 | 默认值 | 说明 |
| --- | --- | --- |
| `ledger.backend` | `memory` | 存储后端：`memory`、`wal` 或 `sql`（多实例集群下 `memory` 与 `wal` 默认 fail-closed，除非在 `fabric.allow_process_local` 显式承认 `ledger`） |
| `ledger.wal_dir` | `./data/ledger-wal` | `backend = "wal"` 时的本地日志与快照目录 |
| `ledger.batch_size` | `64` | `GroupCommitter` 单次攒批上限（`1..=4096`） |
| `ledger.batch_wait` | `2ms` | 攒批等待窗口时长（`0ms..=5s`） |
| `ledger.hot_window_limit` | `100000` | 单分片热窗口保留的已完结单据上限（`0` 表示不限制） |
| `ledger.max_linked_chain` | `64` | 单条 `LINKED` 原子链最大笔数（`1..=1024`） |
