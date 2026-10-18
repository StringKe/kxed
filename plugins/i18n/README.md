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

三个键都要在集群内一致。下列情况启动失败，`config check` 预检给出同一条错误：目录不存在或下面没有任何 `<locale>/*.ftl`，子目录名不是 BCP 47 标签，FTL 有语法错误或重复定义，`supported` 里的语言没有目录，默认语言不在集合里。

`supported` 留空时只建 `locales/zh-CN/` 而不建 `locales/en/` 会启动失败，因为默认语言 `en` 没有目录。只做中文时把 `i18n.default_locale` 改成 `zh-CN`；同时提供英文时两个目录都建。

Livecell 的 `livecell.i18n.supported` 缺省是 `["en"]` 而不是空：Livecell 的目录由代码交入（`LivecellPlugin::with_messages` 或 `with_catalog`，开了 `sdui` 时缺省是组件库内置文案），没有可列举的目录，所以要点名一种语言；这里的目录必须从 `i18n.dir` 读到，空表示「目录里有什么就协商什么」。

`RequestLocale` 只按本 plugin 的 `i18n.supported` 与 `i18n.dir` 协商和取文案。Livecell 应用的 API handler 要与页面同一种语言、同一份应用目录时用 Livecell 的 handler 参数 `RequestLanguage`，它按 `livecell.i18n.supported` 协商，见 [Livecell 页面之外的界面语言](../../docs/LIVECELL.md#页面之外的界面语言)；两个提取器在同一个应用里并用时，两份 `supported` 写同一组语言，同一请求才会选出同一种语言。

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

没有注册 `I18nPlugin` 时，`RequestLocale` 返回 500，code 是 `state_not_registered`。

## 校验文案

`I18nPlugin` 在 start 时还提供 `kxed_core::ValidationMessages`：`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>`（facade feature `validate`）与 `Multipart::next_part` 的文件类型拒绝（feature `multipart`）返回 422 前按本次请求协商出的语言改写每条字段错误的文案，协商规则与 `RequestLocale` 相同。响应体的 `error`、`violations[].rule` 与 `violations[].params` 不随语言变化，客户端按它们判断；`fields` 与 `violations[].message` 是本地化文案。

Fluent key 是 `validation-` 加规则 code，下划线换成连字符；规则参数按同名 Fluent 参数传入，纯数字参数按数字传入，可以参与复数选择；另有 `$field` 是字段显示名，见下文「字段显示名与字段级文案」。

| 规则 | 规则 code | Fluent key | 参数 |
| --- | --- | --- | --- |
| `length` 下限、上限 | `length_min`、`length_max` | `validation-length-min`、`validation-length-max` | `$min`、`$max` |
| `range` 下限、上限 | `range_min`、`range_max` | `validation-range-min`、`validation-range-max` | `$min`、`$max` |
| `pattern`、`contains`、`prefix`、`suffix` | 同名 | `validation-pattern` 等 | `$pattern` |
| `email`、`url`、`credit_card`、`phone_number` | 同名 | `validation-email`、`validation-url`、`validation-credit-card`、`validation-phone-number` | `$reason`，garde 失败原因的 snake_case，例如 `missing_at` |
| `ip` | `ip` | `validation-ip` | `$kind`：`IP`、`IPv4` 或 `IPv6` |
| `matches` | `matches` | `validation-matches` | `$other`，另一个字段的显示名 |
| `ascii`、`alphanumeric`、`required` | 同名 | `validation-ascii` 等 | 无 |
| `FileRule::mime` 白名单 | `file_type` | `validation-file-type` | `$mime` 判定出的类型，`$allowed` 逗号分隔的白名单 |
| `#[garde(custom(..))]` | `custom` | `validation-` 加校验函数返回的文案，例如返回 `coupon-reserved` 时查 `validation-coupon-reserved` | 只有 `$field` |

表里的规则内置 `en` 与 `zh-CN` 两份文案，见 [locales/en/validation.ftl](locales/en/validation.ftl) 与 [locales/zh-CN/validation.ftl](locales/zh-CN/validation.ftl)，应用不用复制。要改措辞时在 `locales/<lang>/` 下写同名 key，应用目录的 key 优先于内置文案。自定义校验的 key 由应用自己写：

```text
validation-length-min = { $field } 请至少输入 { $min } 个字符
validation-coupon-reserved = { $field } 已被占用
```

### 字段显示名与字段级文案

`$field` 与 `matches` 的 `$other` 先查应用目录的 `field-<字段>`，查到就用它作显示名，查不到用原始字段路径。只想改某一个字段的整句文案时写 `validation-<规则>--<字段>`，它优先于同一语言的 `validation-<规则>`；自定义校验同样适用，例如 `validation-coupon-reserved--coupon`。

key 里的字段由字段路径规整得到：`.` 换成 `-`，`[0]`、`[key]` 这类元素下标去掉，下划线与大小写保持原样。同一列表的所有元素共用一个 key，例如 `items[0].name` 与 `items[12].name` 都查 `field-items-name`；路径为空的整体校验失败不查字段级 key。响应体的 `violations[].field` 与 `violations[].params` 仍是原始路径与原始字段名。

```text
field-email = 邮箱
field-password_confirmation = 确认密码
field-items-name = 商品名称
validation-required--items-name = 每个商品都要填写{ $field }
```

### 查找顺序

查找按协商出的语言、默认语言、`en` 的顺序逐个语言进行，每种语言依次查应用目录的 `validation-<规则>--<字段>`、应用目录的 `validation-<规则>`、内置文案的 `validation-<规则>`，所以只在 `en` 下改写的 key 不会挡住中文请求的内置中文。显示名 `field-<字段>` 只在应用目录里按同一语言顺序查。都查不到时保留 garde 的英文原文，不计入 `kxed_i18n_missing_total`。自定义校验函数返回只含小写字母、数字、`-` 与 `_` 的 id 时才按 key 查找，返回英文句子时原样输出。

完整示例见 [examples/http-features](../../examples/http-features/README.md) 的 `GET /greeting`、`POST /locale` 与 `POST /signup`。
