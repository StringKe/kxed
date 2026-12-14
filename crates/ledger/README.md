# kxed-ledger

用整数金额记录借贷、预留、确认和撤销。同步引擎不执行 I/O，持久化由存储层处理。

- 单独嵌入记账引擎时依赖 `kxed-ledger`。
- 在 kxed 应用中启用 `ledger`，通过 `kxed::plugins::ledger` 注册。SQL 存储还需要 `ledger-sql`。

[记账教程](../../docs/guide/27-ledger.md) · [存储与结算规则](docs/LEDGER.md) · [集群示例](../../examples/consensus-ledger/README.md)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
