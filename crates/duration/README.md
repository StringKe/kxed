# 时长与时刻文本（`kxed-duration`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-duration` 提供人类可读时长字符串（如 `1h 30m`、`500ms`）与 RFC 3339 时刻的对称解析和格式化实现。在 `kxed` 主包中，所有内置配置项与 `#[task]`、`#[resident]` 等宏属性均已内置这套语法（在线文档见 [https://kxed.dev/docs](https://kxed.dev/docs)）。

## 快速接入

使用 `kxed = "0.0.19-alpha"` 主包时无需单独引入；在独立工具或配置库中可从 crates.io 直接添加：

```toml
[dependencies]
kxed-duration = "0.0.19-alpha"
```

在结构体字段上标注 `#[serde(with = "kxed_duration")]` 即可直接解析与序列化 `Duration` 或 `Option<Duration>`：

<!-- 不编译：本 README 未挂入 lib.rs doctest -->
```rust,ignore
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct RetryOptions {
    #[serde(with = "kxed_duration")]
    backoff: Duration,
}
```

## 核心接口与支持单位

| 接口 / 项 | 说明 |
| --- | --- |
| `parse_duration`、`format_duration` | 对称解析与格式化时长字符串（如 `1h 30m`、`500ms`、`4.2s`、`1year`） |
| `Serde<T>`、`serialize`、`deserialize` | 支持在结构体字段标注 `#[serde(with = "kxed_duration")]` 直接读写文本时长 |
| 支持单位 | `ns`、`us`、`ms`、`s`、`m`、`h`、`d`、`w`、`M`（按 30.44 天换算）、`y`（按 365.25 天换算），均兼容英文全称与复数形式 |

本 crate 零内部 workspace 依赖，确保 `kxed-macros` 编译期属性检查与运行期配置文件解析使用完全同一套规则。详细配置规则见 [配置参考](../../docs/CONFIGURATION.md)。
