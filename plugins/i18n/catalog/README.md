# kxed-i18n

`kxed-i18n` 是不依赖 kxed runtime 的文案目录与语言协商。普通 HTTP 的 [`kxed-plugin-i18n`](../README.md) 与 Livecell 的 `kxed-livecell` 都用这一份实现，`Locale`、`Catalog`、协商与回退规则在两边是同一个类型、同一套代码。

- `Catalog` 用 [Fluent](https://projectfluent.org/)（FTL）书写文案，语法错误与重复定义在构建时失败。`CatalogBuilder::override_sources` 是唯一允许同名的入口：它加入的条目替换同一语言里已有的同名 key，Livecell 用它让应用文案覆盖组件库预装的内置文案。
- `Locale::parse` 是语言标签的唯一入口：标签只由 ASCII 字母数字与 `-` 组成，不超过 `MAX_LOCALE_BYTES`（64 字节），子标签按 BCP 47 校验（variant 是 5 到 8 个字母数字，或数字开头的 4 个字符），结果是规范写法（`EN-us` -> `en-US`）。协商对 cookie、账户偏好与 `Accept-Language` 的每个标签用同一规则，不合法的值不参与协商。
- `load_dir` 读取 `<dir>/<locale>/*.ftl` 目录树，子目录名是 BCP 47 语言标签。
- `negotiate` 按显式 cookie、账户偏好、`Accept-Language` 的顺序协商，每个来源不在可协商集合里就落到下一个，最后是默认语言。`Accept-Language` 按 q 值从高到低尝试，同权重保持请求头里的顺序，`q=0` 的范围不用，超过 `MAX_ACCEPT_LANGUAGE_BYTES`（1024 字节）的请求头整条不用。
- `I18n` 组合目录、默认语言与可协商集合，构造时用 `check_setup` 校验：默认语言必须在集合里，目录非空时集合里每种语言都要有目录，目录为空时集合只能有一种语言。`admit` 把集合外的语言换成默认语言。
- `PageLanguage` 是取界面文案的参数 trait（协商出的 `Locale` 加可选的应用目录），`Language` 是它在 ctx 之外的值类型；Livecell 的各种 ctx 与 `kxed-plugin-i18n` 的 handler 参数 `RequestLanguage` 都实现它，所以同一个取文案方法在页面与 API handler 里通用。
- `LOCALE_COOKIE`（`kxed_locale`）是用户显式选择语言的 cookie，`cookie_locale` 从 `Cookie` 请求头取值，`locale_set_cookie` 生成 `Set-Cookie` 值（`Path=/`、一年有效、`HttpOnly`、`SameSite=Lax`，HTTPS 下加 `Secure`）。

## 回退规则

`Catalog::message` 与 `message_with`（`I18n::t`、`t_with` 也走这里）的查找顺序：

1. 请求的语言。
2. 回退语言：装进 `I18n`（Livecell 是 `LivecellRuntime::i18n`）时是默认语言，单独使用的 `Catalog` 是 `en`。
3. `en`。
4. key 本身。这一步按请求的语言计入 `Catalog::miss_total`；每个语言第一次缺 key 时写一条 target 为 `kxed::i18n` 的 warn，之后只计数。

回退到第 2、3 步不算缺 key。宿主把 `miss_total` 输出成指标：HTTP 是 `kxed_i18n_miss_total`，Livecell 是 `kxed_livecell_i18n_miss_total`。

找到了 key 但格式化出错时（少传参数、FTL 里用了没注册的函数、`NUMBER` 或 `DATETIME` 收到不接受的参数），Fluent 仍给出文本，出错处换成 `{$name}`、`{RELATIVETIME()}`、`NUMBER()` 这样的占位，选择表达式落到默认变体。这类错误按定义这条文案的语言计入 `Catalog::format_error_total`，与 `miss_total` 同形；每个（语言, key）第一次出错时写一条 target 为 `kxed::i18n` 的 warn，`error` 字段列出 Fluent 的错误，之后只计数。HTTP 宿主把它输出成 `kxed_i18n_format_error_total`。

## 数字、金额与日期

格式数据来自 [ICU4X](https://icu4x.unicode.org/) 编译进二进制的 CLDR，不读系统 locale。ICU4X 没有数据的语言按 `en` 输出；不做时区换算，也不做「3 分钟前」这类相对时间。

| 入口 | 输入 | en | zh-CN |
| --- | --- | --- | --- |
| `I18n::format_number(locale, value, fraction_digits)` | `1234567.891`、`Some(2)` | `1,234,567.89` | `1,234,567.89` |
| `I18n::format_currency(locale, amount, currency_code)` | `1234.5`、`"USD"` | `$1,234.50` | `US$1,234.50` |
| `I18n::format_date(locale, datetime, DateLength::Medium)` | `"2026-10-22"` | `Oct 22, 2026` | `2026年10月22日` |

- `format_number` 的 `fraction_digits` 为 `None` 时保留取值的最短十进制写法，`Some(n)` 时四舍五入并补零到 n 位。
- `format_currency` 的币种是 ISO 4217 三字母代码，大小写不限，小数位取币种的标准位数（`JPY` 零位）；该语言的 CLDR 没有符号的币种写 ISO 代码（en `CHF 1,234.50`），不向 stderr 输出数据缺失提示；不是三个 ASCII 字母时返回 `I18nError::InvalidCurrency`。
- `format_date` 收 RFC 3339 或 ISO 8601 的日期或日期时间，带时刻时连同时分秒输出；时差与时区标注只校验不换算，`2026-10-22T09:05:07+08:00` 显示 09:05:07。`DateLength` 有 `Short`、`Medium`、`Long`，无法解析时返回 `I18nError::InvalidDateTime`。

每个语言的目录注册 Fluent 函数 `NUMBER` 与 `DATETIME`，按这条文案所属的语言输出：

- 数字参数直接写 `{ $count }` 也按语言分组（en `12,345`）；`NUMBER` 的 `useGrouping: "false"` 关闭分组，`minimumFractionDigits` 与 `maximumFractionDigits` 定小数位，`style: "currency"` 加 `currency: "USD"` 输出金额，`type: "ordinal"` 按序数复数选变体。`NUMBER` 只接受 `MessageArg::Number`，`MessageArg::Text("3")` 这样写成数字的文本也不转换；`style: "currency"` 缺币种或币种不是三字母代码时按普通数字输出并计入格式化出错。
- `DATETIME($at)` 的参数是 `MessageArg::Text` 形式的 RFC 3339 或 ISO 8601 文本，与 `format_date` 同一规则；`dateStyle` 取 `short`、`medium`（缺省）、`long`，`full` 按 `long`。数字参数与无法解析的文本计入格式化出错。
