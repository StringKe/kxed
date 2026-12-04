# 文案目录与语言协商核心（kxed-i18n）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

不依赖 kxed 运行时的轻量级 [Fluent](https://projectfluent.org/)（`.ftl`）文案目录、BCP 47 语言协商与 ICU4X 本地化格式化库。HTTP 层的 [`kxed-plugins` 多语言插件](../plugins/docs/I18N.md) 与服务端驱动界面 `kxed-livecell` 共用同一份 `Catalog`、`Locale` 与回退实现（在线文档见 [https://kxed.dev/docs](https://kxed.dev/docs)）。

## 快速接入

在 `kxed` 主包中启用 `i18n` 或 `livecell` 特性即可自动引入；脱离框架单独使用时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-i18n = "0.0.18-alpha"
```

## 核心类型速查

| 类型 / 函数 | 职责说明 |
| --- | --- |
| `Locale` | BCP 47 语言标签解析与规范化（如 `EN-us` -> `en-US`，上限 `MAX_LOCALE_BYTES` 64 字节，自动过滤非法标签） |
| `Catalog` / `load_dir` | 加载 `<dir>/<locale>/*.ftl` 并在构建期校验语法与重名定义；`CatalogBuilder::override_sources` 支持应用文案覆盖组件内置同名 Key；`Catalog::export_prefix(locale, prefix)` 按前缀导出纯静态格式化文案（跳过含 `$var` 动态插值的条目，按回退链补全缺失语种）供前端 JS 消费；`Catalog::replace_from` 支持开发态原子替换静态词库快照 |
| `check_catalog_integrity` | 纯函数词库完整性校验器，返回 `I18nIntegrityReport`：扫描全部 `.ftl` 语法错误与重复 key，以默认语种为基准检查其余支持语种的缺 key、多余 key、空值与跨语种 `{$var}` 占位符变量集一致性 |
| `negotiate` | 按「显式 `kxed_locale` Cookie -> 用户账户偏好 -> `Accept-Language` 权重序（上限 1024 字节） -> 默认语言」选出最佳匹配语言 |
| `I18n` | 封装 `Catalog`、默认语言与 `supported` 集合，通过 `check_setup` 确保每种受支持语言均有对应文案目录；除 `t` / `t_with` 外提供 `t_for(locale, key)` / `t_for_with(locale, key, args)` 与 `export_prefix` / `export_prefix_for(locale_tag, prefix)` 供 Webhook、前端 JS 词库导出、多语种 Sitemap 与后台任务直接查词（非法或未支持标签安全回退默认语言） |
| `PageLanguage` / `Language` | 跨 Livecell 页面上下文与 HTTP `RequestLanguage` 通用的取文案参数 trait |
| `LOCALE_COOKIE` | 默认语言 Cookie 名称（`kxed_locale`）；`cookie_locale` / `locale_set_cookie` 及自定义名称版本 `cookie_locale_named` / `locale_set_cookie_named` 读写一年期 `HttpOnly`、`SameSite=Lax` Cookie（配 `app.name`/`app.slug` 时 `I18nPlugin` 自动使用 `<slug>_locale`） |

## 回退规则

调用 `Catalog::message`、`message_with`（以及 `I18n::t`、`t_with`、`t_for`、`t_for_with`）时按以下四步顺序查找：

1. **当前请求协商出的语言**。
2. **回退语言**：装入 `I18n` 时取配置的 `default_locale`；独立使用 `Catalog` 时取 `en`。
3. **`en`（英文兜底）**。
4. **返回 Key 字符串本身**：仅当走到第 4 步时记为缺失，递增 `Catalog::miss_total`（HTTP 导出为 `kxed_i18n_miss_total`，Livecell 导出为 `kxed_livecell_i18n_miss_total`），且每种语言首次缺 Key 时写一条 `kxed::i18n` 的 `warn` 日志。

格式化容错：命中 Key 但缺少插值变量或函数参数格式错误时，Fluent 不报错中断，而是在出错位置输出 `{$name}`、`NUMBER()` 等占位符并递增 `Catalog::format_error_total`（HTTP 导出为 `kxed_i18n_format_error_total`，每个 `(locale, key)` 首次出错写一条 `warn`）。

## 数字、金额与日期

基于编译内置的 [ICU4X](https://icu4x.unicode.org/) CLDR 数据进行确定性格式化，不依赖宿主机操作系统的 locale 环境：

| Rust 调用入口 | 示例输入 | `en` 输出 | `zh-CN` 输出 |
| --- | --- | --- | --- |
| `I18n::format_number(locale, val, digits)` | `1234567.891`、`Some(2)` | `1,234,567.89` | `1,234,567.89` |
| `I18n::format_currency(locale, amount, code)` | `1234.5`、`"USD"` | `$1,234.50` | `US$1,234.50` |
| `I18n::format_date(locale, iso_str, DateLength::Medium)` | `"2026-10-22"` | `Oct 22, 2026` | `2026年10月22日` |

格式规则与 `.ftl` 内置函数用法：

- **代码格式化细节**：`format_number` 传 `None` 保留最短十进制、传 `Some(n)` 四舍五入补零至 `n` 位；`format_currency` 接收三字母 ISO 4217 币种代码并自动采用该币种标准小数位（如 `JPY` 为 0 位，非法代码返 `InvalidCurrency`）；`format_date` 接收 RFC 3339 / ISO 8601 字符串，原样展示字面时间而不做跨时区换算（非法文本返 `InvalidDateTime`）。
- **在 `.ftl` 模板中调用 `NUMBER` 与 `DATETIME`**：
  - `{ NUMBER($total, style: "currency", currency: "USD") }`：支持 `useGrouping: "false"`、`minimumFractionDigits`、`maximumFractionDigits` 与序数 `type: "ordinal"`（入参须为 `MessageArg::Number`）。
  - `{ DATETIME($at, dateStyle: "long") }`：入参须为 `MessageArg::Text` 形式的 ISO 日期/时间文本，`dateStyle` 支持 `short`、`medium`（默认）与 `long`。
