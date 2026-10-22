# kxed-plugin-i18n

`kxed-plugin-i18n` 给 HTTP/JSON handler 提供多语言文案与请求语言协商。应用经 facade feature `i18n` 使用（`livecell` 隐含它），名字在 `kxed::plugins::i18n` 下。

- `I18nPlugin` 在启动时读取 `i18n.dir` 下的 `<locale>/*.ftl`（[Fluent](https://projectfluent.org/) 语法），提供 `I18n` 与 `LanguageSetup`。
- handler 参数 `RequestLanguage` 按 `kxed_locale` cookie、`Accept-Language` 的顺序在 `i18n.supported` 里协商语言，`t` 与 `t_with` 取文案；它实现 `PageLanguage`，交给 Livecell、SDUI 与 Fly 收 `&impl PageLanguage` 的方法时传 `&language`。
- 账户里存了语言偏好时，`RequestLanguage::prefer(Some(tag))` 重新协商，偏好排在 cookie 之后、请求头之前。提取器本身不读账户偏好。
- 用户在界面上切换语言时，`RequestLanguage::switch_cookie(tag, secure)` 对可协商集合里的语言返回 `LocaleCookie`，放进响应元组即写入 `kxed_locale` cookie；集合外的语言返回 `None`，由应用回 422 或忽略。
- 后台任务没有请求，用 `AppCtxI18n::i18n()` 取 `I18n`，按默认语言或自己给的 `LocaleInputs` 取文案。

`Locale`、目录、协商与回退规则由 [`kxed-i18n`](catalog/README.md) 实现，Livecell 用的是同一个 crate，`kxed_locale` cookie 也同名。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `i18n.dir` | `locales` | 目录树根，相对路径按进程工作目录解析；只有 `I18nPlugin` 读它，只注册 `LivecellPlugin` 时写了它启动失败 |
| `i18n.default_locale` | `en` | 协商失败时的语言，也是缺 key 时的第一个回退语言 |
| `i18n.supported` | `["en"]` | 可协商的语言，列表或环境变量里的逗号分隔文本（`KXED__I18N__SUPPORTED=en,zh-CN`）；必须包含默认语言，其中每种语言都要有目录 |

`i18n.default_locale` 与 `i18n.supported` 是应用里唯一的一份语言清单：`I18nPlugin` 与 `LivecellPlugin` 都读它们，handler 参数 `RequestLanguage`、Livecell 页面与 Fly 账户页对同一个请求选出同一种语言。三个键都要在集群内一致。下列情况启动失败，`config check` 预检给出同一条错误：

- 注册了任一 plugin：`supported` 为空，或默认语言不在集合里。
- 注册了 `I18nPlugin`：`i18n.dir` 不存在或下面没有任何 `<locale>/*.ftl`，子目录名不是 BCP 47 标签，FTL 有语法错误或重复定义，`supported` 里的语言在 `i18n.dir` 下没有目录。
- 注册了 `LivecellPlugin`：`supported` 里的语言不在 Livecell 自己的目录（`LivecellPlugin::with_messages` 或 `with_catalog`）里；没注册 `I18nPlugin` 却写了 `i18n.dir`，这个键没有读者。
- 两个都没注册却写了 `i18n.*`：`config.strict` 下以 `ConfigError::UnregisteredOwners` 失败，报错是 `i18n (I18nPlugin or LivecellPlugin)`，`config.strict = false` 时只写 warn。

只做中文时写 `default_locale = "zh-CN"` 与 `supported = ["zh-CN"]`，只建 `locales/zh-CN/`；同时提供英文时两个目录都建，`supported` 写两种语言。

`RequestLanguage` 的目录取自 `LanguageSetup`：注册了 `I18nPlugin` 时是 `i18n.dir` 的目录；只注册 `LivecellPlugin` 时由它提供页面的应用目录，见 [Livecell 页面之外的界面语言](../../docs/LIVECELL.md#页面之外的界面语言)。两者都注册时 handler 用 `i18n.dir` 的目录，页面用 Livecell 的目录，两边协商出的语言相同；要同一份文案时把两处的 FTL 指向同一组文件。

## 写法

```rust
use axum::http::StatusCode;
use kxed_core::AppErr;
use kxed_plugin_i18n::{LocaleCookie, MessageArg, RequestLanguage};

async fn greeting(language: RequestLanguage) -> String {
    language.t("greeting")
}

async fn room(language: RequestLanguage) -> Result<String, AppErr> {
    let room = MessageArg::from("lobby");
    Err(AppErr::new(StatusCode::NOT_FOUND, language.t_with("room-not-found", &[("room", room)]))
        .with_code("room_not_found"))
}

async fn switch(language: RequestLanguage, tag: String) -> Result<(LocaleCookie, StatusCode), StatusCode> {
    let cookie = language.switch_cookie(tag.trim(), true).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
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

查找顺序是协商出的语言、默认语言、`en`、key 本身，规则见 [kxed-i18n 的回退规则](catalog/README.md#回退规则)。最后一步按请求的语言计入 `Catalog::miss_total`，每种语言第一次缺 key 时写一条 warn；`render_metrics(Some(&i18n))` 把它渲染成 `/metrics` 的 `kxed_i18n_miss_total` counter，标签是 `locale`；Fluent 格式化出错的 `Catalog::format_error_total` 同样渲染成 `kxed_i18n_format_error_total`。

数字、金额与日期按协商出的语言格式化：FTL 里写 `{ NUMBER($total, style: "currency", currency: "USD") }` 或 `{ DATETIME($at, dateStyle: "long") }`，handler 里直接要字符串时调 `I18n::format_number`、`I18n::format_currency` 与 `I18n::format_date`，语言取 `RequestLanguage::locale()`。规则与 en、zh-CN 的输出见 [kxed-i18n 的数字、金额与日期](catalog/README.md#数字金额与日期)。

响应内容随 `Accept-Language` 与 cookie 变化，经过共享缓存时由应用在响应上加 `Vary: Accept-Language, Cookie`。

`I18nPlugin` 与 `LivecellPlugin` 都没有注册时，`RequestLanguage` 返回 500，code 是 `state_not_registered`。

## 校验文案

`I18nPlugin` 在 start 时还提供 `kxed_core::ValidationMessages`：`Valid<Json<T>>`、`Valid<Form<T>>`、`Valid<Query<T>>`（facade feature `validate`）与 `Multipart::next_part` 的文件类型拒绝（feature `multipart`）返回 422 前按本次请求协商出的语言改写每条字段错误的文案，协商规则与 `RequestLanguage` 相同。handler 自己判定的字段错误（邮箱已被占用）写 `ValidationRejection::new_localized(&ctx, &headers, [violation])`，经同一个改写入口，见 [HTTP 教程的返回错误](../../docs/guide/02-http.md#返回错误)；`AppErr::with_field_error` 不经过改写。响应体的 `error`、`violations[].rule` 与 `violations[].params` 不随语言变化，客户端按它们判断；`fields` 与 `violations[].message` 是本地化文案。

<!-- 不编译：只示意写法，Signup、UserId 与 users::email_taken 由应用自己定义 -->
```rust,ignore
use kxed::axum::http::HeaderMap;
use kxed::http::extract::{FieldViolation, Valid, ValidationRejection};

async fn register(ctx: AppCtx, headers: HeaderMap, Valid(Json(form)): Valid<Json<Signup>>) -> Result<Json<UserId>, AppErr> {
    if users::email_taken(&ctx, &form.email).await? {
        let taken = FieldViolation::new("email", "unique", "email is already taken");
        return Err(ValidationRejection::new_localized(&ctx, &headers, [taken]).into());
    }
    Ok(Json(users::insert(&ctx, &form).await?))
}
```

`locales/zh-CN/main.ftl` 里写 `validation-unique = { $field } 已被占用`；没装 i18n plugin 或缺这个 key 时保留传入的英文文案。

Fluent key 是 `validation-` 加规则 code，下划线换成连字符；规则参数按同名 Fluent 参数传入（手写的 `FieldViolation` 用 `.with_param("min", "3")` 逐个加），纯数字参数按数字传入，可以参与复数选择；另有 `$field` 是字段显示名，见下文「字段显示名与字段级文案」。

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

查找按协商出的语言、默认语言、`en` 的顺序逐个语言进行，每种语言依次查应用目录的 `validation-<规则>--<字段>`、应用目录的 `validation-<规则>`、内置文案的 `validation-<规则>`，所以只在 `en` 下改写的 key 不会挡住中文请求的内置中文。显示名 `field-<字段>` 只在应用目录里按同一语言顺序查。都查不到时保留 garde 的英文原文，不计入 `kxed_i18n_miss_total`。自定义校验函数返回只含小写字母、数字、`-` 与 `_` 的 id 时才按 key 查找，返回英文句子时原样输出。

完整示例见 [examples/http-features](../../examples/http-features/README.md) 的 `GET /greeting`、`POST /locale` 与 `POST /signup`。
