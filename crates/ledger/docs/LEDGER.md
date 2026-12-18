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

## 如何判断一批转账的结果

`LedgerEngine::create_transfers` 返回逐笔结果与 `CommittedBatch`。`LedgerService::create_transfers(group_id, transfers).await` 返回 `Result<Vec<CreateTransferResult>, LedgerError>`。外层调用成功后还要逐笔核对。

| 结果 | 含义与处理 |
| --- | --- |
| `Ok { effective_amount }` | 本次执行成功。按实际金额对账，启用余额限制时可能小于请求金额 |
| `Exists` | 同一单号和相同内容已经存在。`is_idempotent_hit()` 为真，不能再累计一次 |
| `ExistsWithDifferentPayload` | 单号已被另一份内容使用。核对原单号和业务请求，保留冲突信息 |
| `VoidedNoop`、`BlockedByTombstone` | 前者是已提交的提前撤销，后者表示原单后来到达时被撤销记录阻止 |
| `LinkedEventFailed` / `LinkedChainOpen` | 链内其他单据失败，或末笔仍带 `LINKED`。检查整条链，避免只重提其中一笔 |
| `NeedColdLoad(id)` | 同步引擎缺少历史单据。服务层会合并相同 ID 的回查，仅重跑涉及该单据的原子链 |

将同一组中除末笔以外的转账标记为 `LINKED`，末笔去掉该标志。一次传入多组时，原子性按链划分。`is_committed()` 只对 `Ok` 和 `VoidedNoop` 返回真。参照[原子链与冷数据回查测试](../tests/runtime_regression.rs)。

### 预留、确认和退款

[部分确认测试](../src/core/tests/finance.rs)从可用余额 1000 开始。

1. 以单号 201 提交 `PENDING`，预留 400，可用余额变为 600。
2. 以新单号 202 提交 `POST_PENDING`，设 `pending_id = 201`，确认 260。剩余 140 一并释放，可用余额回到 740，收款账户的已入账额增加 260。
3. 需要取消未确认的预留时，另建 `VOID_PENDING` 引用原单。超时的预留若返回 `PendingTransferExpired`，核对预留状态并执行撤销。已确认的原单改用 `REFUND`，累计退款超过原额会返回 `ExceedsRefundableAmount`。

### 局内结算

`SessionLedger::buy_in` 记录各账户带入额。`transfer` 要求余额充足，`transfer_up_to` 允许按余额截断并返回实际划转额。用 `is_conserved()` 核对当前总额和带入总额，`checkpoint(timestamp_ms)` 导出只读快照。

`settle()` 封账并返回每个账户的带入额、最终余额和净变化。再次封账返回 `AlreadySettled`。用 `build_payout_transfers(escrow_account_id, base_transfer_id, code)` 为余额大于零的账户构造一条原子链。它只生成流水，应用还需将整条链提交给主账本，并保留同一组转账 ID 供后续核对。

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

### 存储和执行节点

`with_store` 注入 `LedgerStore`，`with_placement` 指定 `LedgerPlacement`，`with_policy` 安装额外的业务检查。SQL 表名可通过 `with_table_prefix` 或 `with_tables` 设置。快照用 `save_snapshot(group_id)` 保存，按提交序列读取增量用 `events_since(group_id, after_seq, limit)`。

| `LedgerError` | HTTP 映射 | 后续处理 |
| --- | --- | --- |
| `ForeignGroup` | 421 `ledger_foreign_rejected` | 本节点没有该组的执行权，重新定位持有该组的节点 |
| `PlacementUnavailable` | 503 `ledger_placement_unavailable` | 等待放置服务恢复，再确认执行节点 |
| `FenceStale` | 409 `ledger_fence_stale` | 当前代次已失效。服务会移除旧分片，后续调用重新获取所有权 |
| `Indeterminate` | 503 `ledger_commit_indeterminate` | 提交结果未知，先按原单号与提交记录对账。重提时保持相同 ID 和内容，避免产生第二笔 |
| `Shutdown` | 503 `ledger_closed` | 当前服务正在关闭，切换到已就绪且具有执行权的节点 |

核对故障恢复时，可按[放置测试](../tests/integration/placement.rs)切换所有权，按[运行时回归测试](../tests/runtime_regression.rs)检查并发换代和原子链回查。集群示例见[共识账本](../../../examples/consensus-ledger/README.md)。
