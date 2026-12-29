# 复式账本

让两个账户完成一笔 `500` 的转账，再用相同流水号重试。分别检查借贷是否平衡、收款账户有没有多记一次。

## 编写记账与平衡查询接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-ledger"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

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

示例在 `wallet` 组的资产编号 `1` 下创建两个账户。金额使用整数 `u128`，小数位由业务约定。若约定以美分计，`500` 表示 5 美元。资产编号本身不决定小数位。

转账从账户 1 记借方，向账户 2 记贷方。账户 1 未设置余额限制，因此即使初始余额为零也能发起本次转账。账户 2 的 `DEBITS_MUST_NOT_EXCEED_CREDITS` 限制的是它自己向外支付的金额。本例只给账户 2 入账，没有测试超支拦截。

## 验证

默认账本保存在进程内。用新进程开始，可避免上次练习写入的流水影响结果。

```bash run
cargo run
```

另开终端开户、转账，并检查试算平衡和累计金额。

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/setup
curl --fail --silent -X POST http://127.0.0.1:8080/transfers/10/500
curl --fail --silent http://127.0.0.1:8080/balance
curl --fail --silent -X POST http://127.0.0.1:8080/transfers/10/500 >/dev/null
curl --fail --silent http://127.0.0.1:8080/balance
```

预期输出如下。

```text output
ready
posted 500
balanced=true credits=500
balanced=true credits=500
```

两次查账各看两个值。`balanced=true` 表示同一资产下，已入账的借贷总额相等，在途借贷总额也相等。即使把一笔平衡的转账重复记两次，两边仍可能相等。因此还要检查账户 2 的 `credits_posted` 仍为 `500`。这是累计贷方入账额，不能直接当作可用余额。

第四条命令把响应体重定向到了 `/dev/null`。去掉重定向再调用一次，可以看到示例如何处理重复请求。它只为新入账返回 `posted`，其他结果都打印成 `rejected`，HTTP 状态仍可能是成功。

| 请求 | 示例响应 | 业务上如何处理 |
| --- | --- | --- |
| 相同流水号 `10`、相同金额 `500` | `rejected Exists` | 原交易已存在，按幂等命中处理，保留原流水号 |
| 相同流水号 `10`、改为金额 `600` | `rejected ExistsWithDifferentPayload` | 请求与原记录冲突，核对原单，不能自动改号重发 |

用第二种请求测试冲突后，再查询 `/balance`，贷方累计仍应是 `500`。换成没用过的流水号会创建新交易，不能用来重试一笔结果未明的转账。见[引擎的重复请求测试](../../crates/ledger/src/core/tests/invariants.rs)。

## 存储后端、多实例约束与局内子账本

单机跨重启保留流水时，在 `ledger.toml` 设置 `backend = "wal"` 并为 `wal_dir` 准备可持久化的目录。重启后复用相同目录，先查账户累计入账，再重试原流水号。多实例使用共享 SQL 或[共识账本](../../examples/consensus-ledger/README.md)。局内结算与存储配置见[账本参考](../../crates/plugins/docs/LEDGER.md)。

多实例共用 `backend = "sql"` 时，同一 `group_id` 必须有唯一所有者处理全部分片调用。多个未组网实例都会自认所有者，非所有者直接调用 `account` 或 `trial_balance` 也会推进 `fence`，导致当前写者报 `FenceStale`；跨实例只读对账应改用不抢权的 `events_since`。其余实例应不装载 `LedgerPlugin`，或通过 `LedgerPlugin::with_placement` 返回 `Foreign` 并将请求转发给唯一所有者。完整的归属前提、读取路径区别与安全交接步骤见[共享 SQL 的单写者与安全交接](../../crates/plugins/docs/LEDGER.md#共享-sql-的单写者与安全交接)，多进程示例见[共享 SQL 归属与交接测试](../../crates/ledger/tests/multiprocess_sql_ownership.rs)。

示例公开了开户和转账接口。正式接入前应限制账户创建权限，按登录身份和业务单据判断谁能转账。开户和转账的批量调用都要逐条处理返回结果。本例的 `/setup` 没有逐条检查开户结果，不能仅凭 `ready` 判断所有账户都已创建。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 多实例启动被拒并提示 `ledger` 为本地后端 | 集群模式下 `ledger.backend` 仍为 `"memory"` 或本地 `"wal"` | 开启 `ledger-sql` 切至共享 SQL 数据库；无外部数据库时改用 `ConsensusPlugin` 复制账本 |
| 写入返回 `FenceStale`，其他实例退出后仍未恢复 | 多个未组网实例共用 SQL 账本时，其他实例调用了 `account`、`trial_balance` 或写入接口，推进了该组 `fence` | 保证同一 `group_id` 只有唯一所有者执行分片调用，非所有者用 `LedgerPlacement` 返回 `Foreign` 并转发请求，只读对账改用 `events_since`；交接时按[安全交接步骤](../../crates/plugins/docs/LEDGER.md#共享-sql-的单写者与安全交接)停写、排空并分配更高 `fence` |
| 转账返回 `rejected` 且提示余额或账户错误 | 账户设置了 `DEBITS_MUST_NOT_EXCEED_CREDITS` 导致超支，或两账户所属 `ledger` 币种编号不一致 | 核对双方账户币种编号与可用余额，避免透支受保护账户 |
| 直接请求 `/balance` 失败 | 示例假定账户 2 已存在，查不到时 `expect` 会触发 panic | 先执行 `/setup`。实际接口应显式处理账户不存在的情况 |

继续阅读 [复式账本插件参考](../../crates/plugins/docs/LEDGER.md)、[共识与复制状态机](28-consensus.md)。
