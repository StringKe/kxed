# 复式账本

创建两个账户，转账 `500` 后检查借贷是否平衡。

## 编写记账与平衡查询接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-ledger"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["ledger"] }
```

新建 `src/main.rs`，注册 `LedgerPlugin` 并编写开户、转账与试算平衡接口。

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

金额用 `u128` 表示，`DEBITS_MUST_NOT_EXCEED_CREDITS` 用于限制透支。

## 验证

启动服务：

```bash run
cargo run
```

另开终端开户、转账，并检查试算平衡和累计金额。

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/setup
curl --fail --silent -X POST http://127.0.0.1:8080/transfers/10/500
curl --fail --silent http://127.0.0.1:8080/balance
```

预期输出如下。

```text output
ready
posted 500
balanced=true credits=500
```

## 存储后端、多实例约束与局内子账本

单机可用 `wal` 持久化。多实例使用共享 SQL 或[共识账本](../../examples/consensus-ledger/README.md)。局内结算与存储配置见[账本参考](../../crates/ledger/docs/LEDGER.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 多实例启动被拒并提示 `ledger` 为本地后端 | 集群模式下 `ledger.backend` 仍为 `"memory"` 或本地 `"wal"` | 开启 `ledger-sql` 切至共享 SQL 数据库；无外部数据库时改用 `ConsensusPlugin` 复制账本 |
| 转账返回 `rejected` 且提示余额或账户错误 | 账户设置了 `DEBITS_MUST_NOT_EXCEED_CREDITS` 导致超支，或两账户所属 `ledger` 币种编号不一致 | 核对双方账户币种编号与可用余额，避免透支受保护账户 |
| 重复提交相同 `tx_id` 未重复入账 | 账本按转账 ID 去重，防止网络重试导致双花 | 属于幂等保护；每笔新业务转账分配全局唯一 `u128` 流水号 |

继续阅读 [复式账本插件参考](../../crates/ledger/docs/LEDGER.md)、[共识与复制状态机](28-consensus.md)。
