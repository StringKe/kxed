# kxed-i18n

`kxed-i18n` 负责 Fluent 目录、语言选择和格式化。应用可自行提供语言来源。需要从 HTTP 请求解析语言、设置 Cookie 或分发多语言路由时，接入[多语言插件](../plugins/docs/I18N.md)。

## 快速接入

`kxed` 主包通过 `i18n` 或 `livecell` 特性引入本包。独立使用时，在 `Cargo.toml` 中声明依赖。

```toml
[dependencies]
kxed-i18n = "0.0.19-alpha"
```

独立应用可把 `locales/en/app.ftl`、`locales/zh-CN/app.ftl` 等文件放在同一目录下。

1. `load_dir(Path::new("locales"))?.build()` 生成目录，同一语言下按文件名顺序加载 `.ftl`。无效的语言子目录、语法错误和重名定义都会导致加载失败。
2. 用 `Locale::parse("zh-CN")?` 等构造支持列表，将目录、默认语言、支持列表传给 `I18n::new`。默认语言必须在支持列表里。目录非空时，每种受支持语言都要有目录。
3. 用 `LocaleInputs` 传入可用信息，调用 `i18n.negotiate(inputs)`。再调用 `i18n.t(&locale, "page-title")` 或 `t_with` 传插值参数。`locale.direction()` 给出页面书写方向，显式文字系统优先于语言默认值。

## 核心类型速查

| 类型 / 函数 | 职责说明 |
| --- | --- |
| `Locale` | BCP 47 语言标签解析与规范化（如 `EN-us` -> `en-US`，上限 `MAX_LOCALE_BYTES` 64 字节，自动过滤非法标签） |
| `Catalog` / `load_dir` | 加载 `<dir>/<locale>/*.ftl` 并在构建期校验语法与重名定义；`CatalogBuilder::override_sources` 支持应用文案覆盖组件内置同名 Key；`Catalog::export_prefix(locale, prefix)` 按前缀导出纯静态格式化文案（跳过含 `$var` 动态插值的条目，按回退链补全缺失语种）供前端 JS 消费；`Catalog::replace_from` 支持开发态原子替换静态词库快照 |
| `check_catalog_integrity` | 纯函数词库完整性校验器，返回 `I18nIntegrityReport`：扫描全部 `.ftl` 语法错误与重复 key，以默认语种为基准检查其余支持语种的缺 key、多余 key、空值与跨语种 `{$var}` 占位符变量集一致性 |
| `negotiate` | 按 `path`、`cookie`、`viewer`、`accept_language`、默认语言的顺序选择。前一项缺失、非法或无法匹配时才读下一项 |
| `I18n` | 封装 `Catalog`、默认语言与 `supported` 集合，通过 `check_setup` 确保每种受支持语言均有对应文案目录；除 `t` / `t_with` 外提供 `t_for(locale, key)` / `t_for_with(locale, key, args)` 与 `export_prefix` / `export_prefix_for(locale_tag, prefix)` 供 Webhook、前端 JS 词库导出、多语种 Sitemap 与后台任务直接查词（非法或未支持标签安全回退默认语言） |
| `PageLanguage` / `Language` | 跨 Livecell 页面上下文与 HTTP `RequestLanguage` 通用的取文案参数 trait |
| `LOCALE_COOKIE` | 默认语言 Cookie 名称（`kxed_locale`）；`cookie_locale` / `locale_set_cookie` 及自定义名称版本 `cookie_locale_named` / `locale_set_cookie_named` 读写一年期 `HttpOnly`、`SameSite=Lax` Cookie（配 `app.name`/`app.slug` 时 `I18nPlugin` 自动使用 `<slug>_locale`） |

## 回退规则

`LocaleInputs.path` 传已提取的语言标签，例如 `zh-CN`。路径选中文案语言后，即使 Cookie 和请求头偏好英文，也使用路径语言。`Accept-Language` 超过 1024 字节时整项跳过。其余按 `q` 从高到低匹配，同权重保留原顺序，`q=0` 和非法权重不参与。

调用 `Catalog::message`、`message_with`（以及 `I18n::t`、`t_with`、`t_for`、`t_for_with`）时按以下四步顺序查找：

1. **当前请求协商出的语言**。
2. **回退语言**：装入 `I18n` 时取配置的 `default_locale`；独立使用 `Catalog` 时取 `en`。
3. **`en`（英文兜底）**。
4. **返回 Key 字符串本身**：仅当走到第 4 步时记为缺失，递增 `Catalog::miss_total`（HTTP 导出为 `kxed_i18n_miss_total`，Livecell 导出为 `kxed_livecell_i18n_miss_total`），且每种语言首次缺 Key 时写一条 `kxed::i18n` 的 `warn` 日志。

格式化容错：命中 Key 但缺少插值变量或函数参数格式错误时，Fluent 不报错中断，而是在出错位置输出 `{$name}`、`NUMBER()` 等占位符并递增 `Catalog::format_error_total`（HTTP 导出为 `kxed_i18n_format_error_total`，每个 `(locale, key)` 首次出错写一条 `warn`）。

## 覆盖和校验文案

应用静态文案可用 `CatalogBuilder::override_sources` 覆盖组件内置值。若要在运行中切换一小组翻译，先用 `validate_message_ftl` 检查单条键值，再用 `OverlayCatalog::from_entries` 构造覆盖目录。构造成功后，通过 `I18n::set_overlay` 切换，`I18n::clear_overlay` 恢复基础目录。每种语言先查覆盖层再查基础目录。例如默认语言是英文时，英文覆盖值不会抢在现有中文基础文案前面。

只发布部分文案时用 `check_message_sources(baseline, &sources)`。它按客户端自带的默认语言核对键名和变量，译文可以少用变量，不能多用。[发布客户端文案](../plugins/docs/I18N.md#发布客户端文案)会自动执行这项检查。

发布前可调用 `check_catalog_integrity(dir, &default_locale, &supported)`，查看 `is_clean()` 和 `issue_count()`。它以默认目录为基准检查翻译缺项、多余项、空值和变量集合。运行时能回退到英文，仍可能存在需要补齐的翻译。

## 逐条读写 FTL

翻译流程要拿到每条正文、改完再写回时，用 `read_messages` 和 `write_messages`：

```rust
use kxed_i18n::{read_messages, write_messages, Locale};

fn main() -> Result<(), kxed_i18n::I18nError> {
    let source = read_messages(&Locale::en(), "play = Play\nscore = Score { $n }\n")?;
    let translated = [("play", "खेलें"), (source[1].key.as_str(), "स्कोर { $n }")];
    let hindi = write_messages(&Locale::parse("hi-IN")?, translated)?;
    assert_eq!(hindi, "play = खेलें\nscore = स्कोर { $n }\n");
    Ok(())
}
```

`MessageEntry` 带键、正文和变量名，比较两种语言的 `variables` 就能查出漏译或多写的变量。注释和术语不列出，写回时不会保留。没有正文或带属性的消息会报错。

## 数字、金额与日期

基于编译内置的 [ICU4X](https://icu4x.unicode.org/) CLDR 数据进行确定性格式化，不依赖宿主机操作系统的 locale 环境：

| Rust 调用入口 | 示例输入 | `en` 输出 | `zh-CN` 输出 |
| --- | --- | --- | --- |
| `I18n::format_number(locale, val, digits)` | `1234567.891`、`Some(2)` | `1,234,567.89` | `1,234,567.89` |
| `I18n::format_currency(locale, amount, code)` | `1234.5`、`"USD"` | `$1,234.50` | `US$1,234.50` |
| `I18n::format_date(locale, iso_str, DateLength::Medium)` | `"2026-10-22"` | `Oct 22, 2026` | `2026年10月22日` |

`I18n::format_number_with` 用 `NumberOptions` 分别控制最少、最多小数位和分组。`I18n::plural_category` 返回取值在该语言里的 CLDR 复数类别，`PluralKind::Ordinal` 用于序数。

格式规则与 `.ftl` 内置函数用法：

- **代码格式化细节**：`format_number` 传 `None` 保留最短十进制、传 `Some(n)` 四舍五入补零至 `n` 位；`format_currency` 接收三字母 ISO 4217 币种代码并自动采用该币种标准小数位（如 `JPY` 为 0 位，非法代码返 `InvalidCurrency`）；`format_date` 接收 RFC 3339 / ISO 8601 字符串，原样展示字面时间而不做跨时区换算（非法文本返 `InvalidDateTime`）。
- **在 `.ftl` 模板中调用 `NUMBER` 与 `DATETIME`**：
  - `{ NUMBER($total, style: "currency", currency: "USD") }`：支持 `useGrouping: "false"`、`minimumFractionDigits`、`maximumFractionDigits` 与序数 `type: "ordinal"`（入参须为 `MessageArg::Number`）。
  - `{ DATETIME($at, dateStyle: "long") }`：入参须为 `MessageArg::Text` 形式的 ISO 日期/时间文本，`dateStyle` 支持 `short`、`medium`（默认）与 `long`。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
