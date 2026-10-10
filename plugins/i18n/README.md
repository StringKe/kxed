# kxed-plugin-i18n

`kxed-plugin-i18n` 给普通 HTTP/JSON handler 提供多语言文案，不需要 Livecell。应用经 facade feature `i18n` 使用，名字在 `kxed::plugins::i18n` 下。

- `I18nPlugin` 在启动时读取 `i18n.dir` 下的 `<locale>/*.ftl`（[Fluent](https://projectfluent.org/) 语法），提供 `I18n`。
- handler 参数 `RequestLocale` 按 `kxed_locale` cookie、`Accept-Language` 的顺序协商语言，`t` 与 `t_with` 取文案。
- 账户里存了语言偏好时，`RequestLocale::prefer(Some(tag))` 重新协商，偏好排在 cookie 之后、请求头之前。提取器本身不读账户偏好。
- 用户在界面上切换语言时，`RequestLocale::switch_cookie(tag, secure)` 对可协商集合里的语言返回 `LocaleCookie`，放进响应元组即写入 `kxed_locale` cookie；集合外的语言返回 `None`，由应用回 422 或忽略。
- 后台任务没有请求，用 `AppCtxI18n::i18n()` 取 `I18n`，按默认语言或自己给的 `LocaleInputs` 取文案。

`Locale`、目录、协商与回退规则由 [`kxed-i18n`](catalog/README.md) 实现，Livecell 用的是同一个 crate，`kxed_locale` cookie 也同名，同一浏览器的语言选择与回退结果在两边一致。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `i18n.dir` | `locales` | 目录树根，相对路径按进程工作目录解析 |
| `i18n.default_locale` | `en` | 协商失败时的语言，也是缺 key 时的第一个回退语言 |
| `i18n.supported` | `[]` | 可协商的语言；为空时取 `dir` 下全部子目录，`default_locale` 的目录必须在其中；非空时必须包含默认语言，其中每种语言都要有目录 |

三个键都要在集群内一致。下列情况启动失败，`KXED_CONFIG_CHECK=1` 预检给出同一条错误：目录不存在或下面没有任何 `<locale>/*.ftl`，子目录名不是 BCP 47 标签，FTL 有语法错误或重复定义，`supported` 里的语言没有目录，默认语言不在集合里。

`supported` 留空时只建 `locales/zh-CN/` 而不建 `locales/en/` 会启动失败，因为默认语言 `en` 没有目录。只做中文时把 `i18n.default_locale` 改成 `zh-CN`；同时提供英文时两个目录都建。

Livecell 的 `livecell.i18n.supported` 缺省是 `["en"]` 而不是空：Livecell 的应用目录由代码经 `LivecellPlugin::catalog` 交入，可以没有目录只用组件库内置文案，所以要点名一种语言；这里的目录必须从 `i18n.dir` 读到，空表示「目录里有什么就协商什么」。

## 写法

```rust
use axum::http::StatusCode;
use kxed_core::AppErr;
use kxed_plugin_i18n::{LocaleCookie, MessageArg, RequestLocale};

async fn greeting(locale: RequestLocale) -> String {
    locale.t("greeting")
}

async fn room(locale: RequestLocale) -> Result<String, AppErr> {
    let room = MessageArg::from("lobby");
    Err(AppErr::new(StatusCode::NOT_FOUND, locale.t_with("room-not-found", &[("room", room)]))
        .with_code("room_not_found"))
}

async fn switch(locale: RequestLocale, tag: String) -> Result<(LocaleCookie, StatusCode), StatusCode> {
    let cookie = locale.switch_cookie(tag.trim(), true).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok((cookie, StatusCode::NO_CONTENT))
}
```

`locales/en/main.ftl`：

```text
greeting = Hello
room-not-found = Room { $room } does not exist
```

`locales/zh-CN/main.ftl`：

```text
greeting = 你好
room-not-found = 房间 { $room } 不存在
```

查找顺序是协商出的语言、默认语言、`en`、key 本身，规则见 [kxed-i18n 的回退规则](catalog/README.md#回退规则)。最后一步按请求的语言计入 `Catalog::missing_total`，每种语言第一次缺 key 时写一条 warn；`render_metrics(Some(&i18n))` 把它渲染成 `/metrics` 的 `kxed_i18n_missing_total` counter，标签是 `locale`。

响应内容随 `Accept-Language` 与 cookie 变化，经过共享缓存时由应用在响应上加 `Vary: Accept-Language, Cookie`。

没有注册 `I18nPlugin` 时，`RequestLocale` 返回 500，code 是 `state_missing`。

## 校验文案

同时打开 facade feature `validate` 时，`I18nPlugin` 在 start 时还提供 `kxed_core::ValidationMessages`，`Valid<Json<T>>`、`Valid<Form<T>>` 与 `Valid<Query<T>>` 返回 422 前按本次请求协商出的语言改写每条字段错误的文案，协商规则与 `RequestLocale` 相同。响应体的 `error`、`violations[].rule` 与 `violations[].params` 不随语言变化，客户端按它们判断；`fields` 与 `violations[].message` 是本地化文案。

Fluent key 是 `validation-` 加规则 code，下划线换成连字符；规则参数按同名 Fluent 参数传入，纯数字参数按数字传入，可以参与复数选择；另有 `$field` 是字段路径，例如 `items[0].name`。

| garde 规则 | 规则 code | Fluent key | 参数 |
| --- | --- | --- | --- |
| `length` 下限、上限 | `length_min`、`length_max` | `validation-length-min`、`validation-length-max` | `$min`、`$max` |
| `range` 下限、上限 | `range_min`、`range_max` | `validation-range-min`、`validation-range-max` | `$min`、`$max` |
| `pattern`、`contains`、`prefix`、`suffix` | 同名 | `validation-pattern` 等 | `$pattern` |
| `email`、`url`、`credit_card`、`phone_number` | 同名 | `validation-email`、`validation-url`、`validation-credit-card`、`validation-phone-number` | `$reason`，garde 失败原因的 snake_case，例如 `missing_at` |
| `ip` | `ip` | `validation-ip` | `$kind`：`IP`、`IPv4` 或 `IPv6` |
| `matches` | `matches` | `validation-matches` | `$other`，另一个字段名 |
| `ascii`、`alphanumeric`、`required` | 同名 | `validation-ascii` 等 | 无 |
| `#[garde(custom(..))]` | `custom` | `validation-` 加校验函数返回的文案，例如返回 `coupon-reserved` 时查 `validation-coupon-reserved` | 只有 `$field` |

查找顺序与 `t_with` 相同：协商出的语言、默认语言、`en`。都查不到时保留 garde 的英文原文，不计入 `kxed_i18n_missing_total`。自定义校验函数返回只含小写字母、数字、`-` 与 `_` 的 id 时才按 key 查找，返回英文句子时原样输出。

```text
validation-length-min = { $min ->
    [one] { $field } must be at least { $min } character
   *[other] { $field } must be at least { $min } characters
}
validation-coupon-reserved = { $field } is reserved
```

中文应用把下面这份覆盖全部内置规则的目录存为 `locales/zh-CN/validation.ftl`，按业务改写措辞即可：

```text
validation-length-min = { $field } 至少 { $min } 个字符
validation-length-max = { $field } 最多 { $max } 个字符
validation-range-min = { $field } 不能小于 { $min }
validation-range-max = { $field } 不能大于 { $max }
validation-pattern = { $field } 格式不正确
validation-contains = { $field } 必须包含 { $pattern }
validation-prefix = { $field } 必须以 { $pattern } 开头
validation-suffix = { $field } 必须以 { $pattern } 结尾
validation-email = { $field } 不是有效的邮箱地址
validation-url = { $field } 不是有效的网址
validation-credit-card = { $field } 不是有效的银行卡号
validation-phone-number = { $field } 不是有效的电话号码
validation-ip = { $field } 不是有效的 { $kind } 地址
validation-matches = { $field } 必须与 { $other } 一致
validation-ascii = { $field } 只能包含 ASCII 字符
validation-alphanumeric = { $field } 只能包含字母和数字
validation-required = { $field } 不能为空
```

完整示例见 [examples/http-features](../../examples/http-features/README.md) 的 `GET /greeting`、`POST /locale` 与 `POST /signup`。
