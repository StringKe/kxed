# kxed-duration

在配置和宏参数中使用 `1h 30m` 或 `500ms` 表示时长。`kxed-duration` 解析和格式化时长，也可将 `SystemTime` 格式化为整秒精度的 UTC 文本。需要读取 RFC 3339 时间时，见 [SeaORM 时间精度](../plugins/docs/SEAORM.md#时间精度)。

## 快速接入

只填写框架配置时可直接使用时长字符串。在独立工具或配置库里需要引用 `kxed_duration` 时，添加以下依赖。

```toml
[dependencies]
kxed-duration = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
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
    #[serde(default, with = "kxed_duration")]
    timeout: Option<Duration>,
}
```

## 核心接口与支持单位

| 接口 / 项 | 说明 |
| --- | --- |
| `parse_duration`、`format_duration` | 对称解析与格式化时长字符串（如 `1h 30m`、`500ms`、`4.2s`、`1year`） |
| `Serde<T>`、`serialize`、`deserialize` | 支持在结构体字段标注 `#[serde(with = "kxed_duration")]` 直接读写文本时长 |
| `format_rfc3339_seconds`、`format_timestamp` | 输入 `SystemTime`，丢弃亚秒部分，输出以 `Z` 结尾的 UTC 时刻。前者返回实现 `Display` 的包装值，后者直接返回 `String` |
| 支持单位 | `ns`、`us`、`ms`、`s`、`m`、`h`、`d`、`w`、`M`（按 30.44 天换算）、`y`（按 365.25 天换算），均兼容英文全称与复数形式 |

## 容易写错的值

- `1h30m`、`1h 30min` 和 `1.5h` 都是 5400 秒。解析后再次格式化会使用规范写法。`0` 和 `0s` 都能解析，格式化统一得到 `0s`。
- `m` 表示分钟，`M` 表示按固定秒数换算的月。每月某日执行请用 [Cron](../runtime/docs/TASK.md#5-trigger-和-cron-occurrence)，避免用固定时长推算日历。
- 空白文本返回 `Error::Empty`，`5x` 返回 `UnknownUnit`，`0.5ns` 和超出可表示范围的数值返回 `NumberOverflow`。完整例子见[解析测试](src/duration/tests.rs)。

宏属性检查和运行时配置共用这套解析器。具体配置仍可能要求时长大于零或设有上限，见[配置参考](../../docs/reference/CONFIGURATION.md)。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
