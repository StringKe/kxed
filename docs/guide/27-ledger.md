# 复式账本

本篇用 `LedgerPlugin` 创建双边账户、执行复式转账并核验试算平衡，适合金融资金、游戏资产与虚拟币结算场景。

## 编写记账与平衡查询接口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)。

第 1 步，新建 `Cargo.toml`，启用 `ledger` 特性：

```toml
[package]
name = "guide-ledger"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.2-alpha", features = ["ledger"] }
```

第 2 步，注册 `LedgerPlugin` 并编写开户、转账与试算平衡接口，写 `src/main.rs`：

```rust
use kxed::plugins::ledger::{
    Account, AccountFlags, AppCtxLedger, CreateTransferResult, LedgerPlugin, Transfer,
    TransferFlags,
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

## 存储后端与局内子账本

- **切换持久化**：在 `config/ledger.toml` 将 `backend` 设为 `"wal"`（本地 `blake3` 校验日志 + 快照）或 `"sql"`（开启 `ledger-sql` 接入 SeaORM SQLite/PostgreSQL）。
- **高频局内结算**：调用 `ctx.ledger()?.new_session(session_id, ledger)` 创建纯内存 `SessionLedger`，在局内零延迟划转并在结束时生成原子净额结算流水。

## 参考

- [复式账本插件参考](../../crates/plugins/docs/LEDGER.md)：两阶段预留、`LINKED` 原子链、防超退与全部配置键说明
- [共识与复制状态机](28-consensus.md)：需要多节点强一致共识复制的账本部署模式
