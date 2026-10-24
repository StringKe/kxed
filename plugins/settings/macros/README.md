# kxed-plugin-settings-macros

`kxed-plugin-settings-macros` 提供 `#[derive(SettingsGroup)]`。它是 `kxed-plugin-settings` 的实现依赖，应用经 `kxed_plugin_settings::SettingsGroup` 或 facade 的 `kxed::plugins::settings::SettingsGroup` 使用，不直接依赖本 package。

展开结果是 `SettingsGroup` 的实现，包含组名 `NAME`、显示名 `LABEL` 与设置页字段 `FIELDS`。生成的路径先找应用直接依赖的 `kxed-plugin-settings`，没有时用 `kxed::plugins::settings`。

| 写法 | 作用 |
| --- | --- |
| `#[settings(name = "billing")]` | 组名，也是 `kxed_settings` 的主键；缺省是结构体名的 snake_case，1 到 64 字节的 `[a-z0-9_.-]`，不合规时编译失败 |
| `#[settings(label = "Billing")]` | 设置页的标题；缺省由结构体名推出，`BillingRules` 得到 `Billing rules`，与 `name` 无关 |
| `#[settings(label_key = "billing")]` | 标题的应用目录 key（`SettingsGroup::LABEL_KEY`），设置页按页面语言取文案；与 `label` 只能写一个，这时 `LABEL` 是由结构体名推出的缺省值，只用于日志 |
| 字段上的 `#[settings(label = "..", help = "..")]` | 字段在设置页的标签与说明，原样显示 |
| 字段上的 `#[settings(label_key = "..", help_key = "..")]` | 标签与说明的应用目录 key，设置页按页面语言取文案；`label` 与 `label_key`、`help` 与 `help_key` 各自只能写一个 |
| 字段上的 `#[settings(skip)]` | 字段照常存取，不在设置页出现 |

设置页能编辑的字段类型是 `bool`、整数、`f32`、`f64`、`String` 与它们的 `Option`，其他类型的字段要写 `skip`，否则编译失败。存储与设置页都按 Rust 字段名读写 JSON 键，所以 serde 的 `rename`、`rename_all` 与 `flatten` 编译失败；`#[serde(skip)]`（含 `skip_serializing`、`skip_deserializing` 与 `skip_serializing_if`）的字段不进存储，设置页上改了也保存不下来，所以这样的字段必须同时写 `#[settings(skip)]`，否则编译失败；泛型结构体与元组结构体同样不接受。目录 key 要是 Fluent 的 message id（字母开头，其后是字母、数字、`-` 与 `_`），否则编译失败；key 由应用经 `LivecellPlugin::with_messages` 装进的目录提供，目录里没有这条时页面显示 key 本身。

展开结果还把组名与类型登记进进程内的清单，`SettingsPlugin` 在 `config check` 预检与启动时检查：同一个 binary 里两个类型声明了同一个组名时以配置错误失败，两边会互相覆盖对方的存储。手写的 `impl SettingsGroup` 不登记。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-settings-macros --open` 生成。
