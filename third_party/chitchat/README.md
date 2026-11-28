# kxed-chitchat

> 本包是为 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架维护的专用发布包：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-chitchat` 基于上游 [quickwit-oss/chitchat](https://github.com/quickwit-oss/chitchat) `0.14.0` 维护，为 `kxed-runtime` 提供 Scuttlebutt gossip 集群成员发现与状态传播能力。

业务应用请直接引入主包 [`kxed`](https://crates.io/crates/kxed)，无需单独依赖本包。本包维护的补丁详情与上游跟踪条件见 [third_party/README.md](https://github.com/StringKe/kxed/blob/main/third_party/README.md)。

## 上游出处与许可证

- 上游项目：[quickwit-oss/chitchat](https://github.com/quickwit-oss/chitchat)（版本 `0.14.0`）
- 上游作者：`Quickwit, Inc. <hello@quickwit.io>`
- 许可证：MIT（保留上游 `LICENSE`）
