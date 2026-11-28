# kxed-plugins

> 属于 [kxed](https://crates.io/crates/kxed) 复式账本组件（[官网](https://kxed.dev) | [源码](https://github.com/StringKe/kxed)）。

面向金融、游戏与虚拟币场景的 Sans-I/O 复式账本与局内结算官方插件。

## 核心能力

- **Sans-I/O 复式账本内核**：`LedgerEngine` 纯同步、零浮点、零外部 I/O，基于 `u128` 四元余额（`debits_pending` / `debits_posted` / `credits_pending` / `credits_posted`）执行试算平衡核验（`TrialBalance`）。
- **完备转账语义**：支持 `LINKED` 跨资产域原子链、两阶段冻结预留（`PENDING` / `POST_PENDING` / `VOID_PENDING`）、自动截断余额（`BALANCING_DEBIT` / `BALANCING_CREDIT`）、防累计超退（`REFUND`）、防悬挂冲正墓碑（`VOID_OR_TOMBSTONE`）与冷单回查协作（`NeedColdLoad`）。
- **多后端持久化存储**：`LedgerStore` 统一抽象 `MemoryLedgerStore`（内存）、`LocalWalStore`（`blake3` 帧校验 + 原子快照压缩）与 `SqlLedgerStore`（启用 `storage-sql` / facade `ledger-sql` 对接 SeaORM SQLite/PostgreSQL）。
- **分片异步运行时**：`LedgerService` 按 `group_id` 驱动独立分片 Actor 与 `GroupCommitter` 攒批落盘，通过 `LedgerPlacement` SPI 对接单机 `LocalLedgerPlacement` 或 `kxed` 宿主自动注入的 Fabric HRW 放置与 Fencing 令牌。
- **高频局内子账本**：`SessionLedger` 提供纯内存多人带入、零延迟划转、检查点与原子净额结算回写流水生成。

## 快速示例

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::ledger::{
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

在主包 `kxed` 中开启 `ledger`（或连同 SQL 后端开启 `ledger-sql` 与 `seaorm-sqlite` / `seaorm-postgres`），注册 `LedgerPlugin::new()` 后在任意 `AppCtx` 中调用 `ctx.ledger()?` 获取 `Arc<LedgerService>`：

| 配置项 | 默认值 | 说明 |
| --- | --- | --- |
| `ledger.backend` | `memory` | 存储后端：`memory`、`wal` 或 `sql`（多进程集群下 `memory` 与 `wal` 默认 fail-closed，除非在 `fabric.allow_process_local` 显式承认 `ledger`） |
| `ledger.wal_dir` | `./data/ledger-wal` | `backend = "wal"` 时的本地日志与快照目录 |
| `ledger.batch_size` | `64` | `GroupCommitter` 单次攒批上限（`1..=4096`） |
| `ledger.batch_wait` | `2ms` | 攒批等待窗口时长（`0ms..=5s`） |
| `ledger.hot_window_limit` | `100000` | 单分片热窗口保留的已完结单据上限（`0` 表示不限制） |
| `ledger.max_linked_chain` | `64` | 单条 `LINKED` 原子链最大笔数（`1..=1024`） |
