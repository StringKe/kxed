# 复式账本

本篇用 `LedgerPlugin` 创建双边账户、执行复式转账并核验试算平衡，适合金融资金、游戏资产与虚拟币结算场景。

## 编写记账与平衡查询接口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)。

第 1 步，新建 `Cargo.toml`，启用 `ledger` 特性：

```toml
[package]
name = "guide-ledger"
version = "0.0.16-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.16-alpha", features = ["ledger"] }
```

第 2 步，注册 `LedgerPlugin` 并编写开户、转账与试算平衡接口，写 `src/main.rs`：

```rust
use kxed::plugins::ledger::{
    Account, AccountFlags, CreateTransferResult, LedgerPlugin, Transfer, TransferFlags,
};
use kxed::prelude::*;

const GROUP: &str = "wallet";
const LEDGER_USD: u32 = 1;

async fn setup(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let ledger = ctx.ledger()?;
    let accounts = vec![
        Account::new(1, LEDGER_USD, 100, AccountFlags::NONE),
        Account::new(2, LEDGER_USD, 101, AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS),
    ];
    ledger.create_accounts(GROUP, accounts).await?;
    Ok("ready\n")
}

async fn transfer(ctx: AppCtx, Path((tx_id, amount)): Path<(u128, u128)>) -> Result<String, AppErr> {
    let ledger = ctx.ledger()?;
    let tx = Transfer::new(tx_id, 1, 2, amount, LEDGER_USD, 10, TransferFlags::NONE);
    let results = ledger.create_transfers(GROUP, vec![tx]).await?;
    match results.first() {
        Some(CreateTransferResult::Ok { effective_amount }) => {
            Ok(format!("posted {effective_amount}\n"))
        }
        Some(other) => Ok(format!("rejected {other:?}\n")),
        None => Ok("empty\n".to_owned()),
    }
}

async fn balance(ctx: AppCtx) -> Result<String, AppErr> {
    let ledger = ctx.ledger()?;
    let tb = ledger.trial_balance(GROUP, LEDGER_USD).await?;
    let user = ledger.account(GROUP, 2).await?.expect("account 2 exists");
    Ok(format!("balanced={} credits={}\n", tb.balanced, user.credits_posted))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(LedgerPlugin::new())
        .routes(|router| {
            router
                .route("/setup", post(setup))
                .route("/transfers/{id}/{amount}", post(transfer))
                .route("/balance", get(balance));
        })
        .run()
        .await
}
```

- `LedgerPlugin::new()` 按分片 `group_id` 驱动独立 Actor 与 `GroupCommitter` 攒批落盘，全部金额使用 `u128` 无浮点运算。
- `AccountFlags::DEBITS_MUST_NOT_EXCEED_CREDITS` 在内核层强制借方不超过贷方，防止余额透支。

## 验证

启动服务：

```bash run
cargo run
```

依次初始化账户、执行一笔 `500` 的转账并查询试算平衡与账户贷方累计：

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/setup
curl --fail --silent -X POST http://127.0.0.1:8080/transfers/10/500
curl --fail --silent http://127.0.0.1:8080/balance
```

预期输出：

```text output
ready
posted 500
balanced=true credits=500
```

## 存储后端、多实例约束与局内子账本

> [!WARNING]
> 多实例集群下 `ledger.backend = "memory"` 与本地 `"wal"` 均会被启动门禁默认 fail-closed 拦截，防止不同实例各自记账导致分叉。多实例部署须切换为共享 SQL 后端，或改用 [共识与复制状态机](28-consensus.md) 走 Raft 日志复制。

- **单机与多实例持久化**：单实例可在 `config/ledger.toml` 设 `backend = "wal"`（本地 `blake3` 校验日志 + 原子快照）；多实例开启 `ledger-sql` 与 `seaorm-postgres`（或 `seaorm-sqlite`）、注册 `SeaOrmPlugin` 并设 `ledger.backend = "sql"`，让全集群分片通过共享数据库和 Fabric fencing 令牌协同持久化。
- **高频局内结算**：调用 `ctx.ledger()?.new_session(session_id, ledger)` 创建纯内存 `SessionLedger`，在局内零延迟划转并在结束时生成原子净额结算流水。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 多实例启动被拒并提示 `ledger` 为本地后端 | 集群模式下 `ledger.backend` 仍为 `"memory"` 或本地 `"wal"` | 开启 `ledger-sql` 切至共享 SQL 数据库；无外部数据库时改用 `ConsensusPlugin` 复制账本 |
| 转账返回 `rejected` 且提示余额或账户错误 | 账户设置了 `DEBITS_MUST_NOT_EXCEED_CREDITS` 导致超支，或两账户所属 `ledger` 币种编号不一致 | 核对双方账户币种编号与可用余额，避免透支受保护账户 |
| 重复提交相同 `tx_id` 未重复入账 | 账本按转账 ID 去重，防止网络重试导致双花 | 属于幂等保护；每笔新业务转账分配全局唯一 `u128` 流水号 |

## 参考

- [复式账本插件参考](../../crates/plugins/docs/LEDGER.md)：两阶段预留、`LINKED` 原子链、防超退与全部配置键说明
- [共识与复制状态机](28-consensus.md)：需要零外部数据库、多节点强一致共识复制的账本部署模式
