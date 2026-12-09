# kxed-ledger

Sans-I/O 复式记账引擎、按分片攒批运行时、两阶段预留与内存 / 本地 WAL / SQL（SeaORM）存储插件。

可直接依赖 `kxed-ledger`，或通过 [`kxed`](https://crates.io/crates/kxed) 的 `ledger` / `ledger-sql` feature 引入并经 `kxed::plugins::ledger` 使用。

- 官网与文档：<https://kxed.dev>
- 仓库：<https://github.com/StringKe/kxed>
- 设计与合同：[`docs/LEDGER.md`](docs/LEDGER.md)
