# kxed-llrt

> 本包是为 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架维护的专用发布包：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-llrt` 基于上游 [awslabs/llrt](https://github.com/awslabs/llrt) 维护，将 `web-ssr` 所需的 17 个 LLRT 模块与基础库合并为单个 crate，为 `kxed-plugins` 提供基于 `rquickjs 0.15` 的 Web API 运行时能力。

业务应用请直接引入主包 [`kxed`](https://crates.io/crates/kxed)，无需单独依赖本包。本包维护的合并范围、补丁详情与上游跟踪条件见 [third_party/README.md](https://github.com/StringKe/kxed/blob/main/third_party/README.md#kxed-llrt-0100-beta)。

## 上游出处与许可证

- 上游项目：[awslabs/llrt](https://github.com/awslabs/llrt)（提交 `b46af928ce82401125a2247ddc185372074c8a4e`）
- 许可证：Apache-2.0（保留上游 `LICENSE` 与 `NOTICE`）
