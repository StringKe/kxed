# 设置组派生宏（kxed-plugin-settings-macros）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

提供 `#[derive(SettingsGroup)]` 过程宏，将普通 Rust 结构体生成为可持久化存储并可自动渲染 Fly 后台表单的运行期设置组。应用无需直接依赖本子 crate，在 `Cargo.toml` 开启主包 `kxed` 的 `settings` 特性后直接使用 `kxed::plugins::settings::SettingsGroup` 即可（在线文档见 [https://kxed.dev/docs](https://kxed.dev/docs)）。

## 快速用法

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = ["settings"] }
```

<!-- 不编译：proc-macro 子 crate 无运行时依赖，完整运行示例见上层 kxed-plugin-settings -->
```rust,ignore
use kxed::plugins::settings::SettingsGroup;
use kxed::prelude::*;

#[derive(SettingsGroup, Serialize, Deserialize, Default)]
#[settings(name = "billing", label = "计费与试用设置")]
pub struct BillingSettings {
    #[settings(label = "免费试用天数", help = "新注册租户默认享有的试用期")]
    pub trial_days: u32,

    #[settings(label_key = "billing-invoice-prefix")]
    pub invoice_prefix: String,

    #[settings(skip)]
    pub internal_webhook_token: Option<String>,
}
```

## 属性参数速查

| 标注位置 | 属性写法 | 作用与约束 |
| --- | --- | --- |
| 结构体 | `#[settings(name = "billing")]` | 数据库 `kxed_settings` 表主键组名；省略时取结构体名的 `snake_case`（`1..=64` 字节 `[a-z0-9_.-]`） |
| 结构体 | `#[settings(label = "..")]` 或 `label_key = ".."` | Fly 设置页标题字面量或 Fluent 多语言目录 key（两者二选一；均省略时由结构体名推导） |
| 字段 | `#[settings(label = "..", help = "..")]` | 字段在 Fly 设置页显示的标签与辅助说明文本 |
| 字段 | `#[settings(label_key = "..", help_key = "..")]` | 字段标签与说明的多语言 Fluent key（与字面量二选一，配合 `LivecellPlugin::with_messages` 翻译） |
| 字段 | `#[settings(skip)]` | 该字段照常参与数据库存取，但不在 Fly 可视化设置页中渲染表单项 |

## 编译期校验约束

- **可视化表单支持类型**：未标注 `#[settings(skip)]` 的字段类型必须为 `bool`、有符号/无符号整数、`f32`、`f64`、`String` 或它们的 `Option<..>`；复杂嵌套类型请加 `#[settings(skip)]`。
- **JSON 字段名一致**：禁止在字段或结构体上使用 `#[serde(rename)]`、`rename_all` 或 `flatten`；使用了 `#[serde(skip)]` 系列属性的字段必须同步标注 `#[settings(skip)]`，防止页面修改后无法落盘；不支持泛型结构体或元组结构体。
- **全局组名唯一自检**：宏展开时自动将组名登记至进程清单，同一二进制内若有两个结构体使用了相同组名，`config check` 与应用启动会直接报错拦截，杜绝互相覆盖存储。
