# 多语言国际化（kxed-plugin-i18n）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为 HTTP / JSON 接口与输入校验提供基于 [Fluent](https://projectfluent.org/)（`.ftl`）的多语言文案翻译、语言协商、语言切换 Cookie 以及本地化数字/金额/日期格式化，并与 Livecell 页面共用同一份语言配置清单。底层目录与协商核心见 [kxed-i18n](catalog/README.md)，实战步骤见 [HTTP 扩展教程](../../docs/guide/14-http-extras.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `i18n` 特性（启用 `livecell` 时已自动包含；独立组装可依赖 `kxed-plugin-i18n = "0.0.1-alpha"`）：

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = ["i18n"] }
```

在应用配置文件中声明支持的语言清单，并在项目根目录准备语言文案文件：

```toml
[i18n]
dir = "locales"
default_locale = "zh-CN"
supported = ["zh-CN", "en"]
```

`locales/zh-CN/main.ftl` 与 `locales/en/main.ftl` 示例：

```text
# locales/zh-CN/main.ftl
greeting = 你好，{ $name }！

# locales/en/main.ftl
greeting = Hello, { $name }!
```

在应用中注册 `I18nPlugin`，即可通过提取器 `RequestLanguage` 自动按 `kxed_locale` Cookie -> `Accept-Language` 请求头协商语言并渲染文案：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::http::StatusCode;
use kxed::plugins::i18n::{I18nPlugin, LocaleCookie, MessageArg, RequestLanguage};
use kxed::prelude::*;

async fn greet(lang: RequestLanguage) -> String {
    lang.t_with("greeting", &[("name", MessageArg::from("kxed"))])
}

async fn switch_locale(lang: RequestLanguage, tag: String) -> Result<(LocaleCookie, StatusCode), StatusCode> {
    let cookie = lang.switch_cookie(tag.trim(), true).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok((cookie, StatusCode::NO_CONTENT))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(I18nPlugin)
        .routes(|router| {
            router.route("/greet", get(greet));
            router.route("/locale", post(switch_locale));
        })
        .run()
        .await
}
```

## 核心用法

### 写法

子 crate 可编译用法示例：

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

常用交互场景说明：

- **结合用户账户语言偏好**：若数据库用户资料中存有偏好语言，调用 `lang.prefer(user.locale.as_deref())` 重新协商（优先级排在显式 `kxed_locale` Cookie 之后、浏览器 `Accept-Language` 之前）。
- **后台任务无请求翻译**：Task 与 Cron 中调用 `ctx.i18n()?.t(key)`（或指定 `LocaleInputs`）取文案。
- **数字、金额与日期本地化**：支持在 `.ftl` 中直接写 `{ NUMBER($total, style: "currency", currency: "USD") }` 与 `{ DATETIME($at, dateStyle: "long") }`，也可在 Rust 代码中调用 `I18n::format_number`、`format_currency`、`format_date`（输出规则见 [数字、金额与日期](catalog/README.md#数字金额与日期)）。经过共享 CDN 缓存的响应请添加 `Vary: Accept-Language, Cookie`。

### 校验文案

注册 `I18nPlugin` 后，所有 `Valid<Json<T>>`、`Valid<Form<T>>`、`Multipart` 文件类型校验以及 Procedure 输入校验在返回 422 之前，都会自动按当前请求协商语言翻译 `fields` 与 `violations[].message`（内置完整的 `en` 与 `zh-CN` 默认规则文案，无需手写即可开箱使用；响应中的 `rule` 与 `params` 保持语言无关供前端逻辑判断）。

业务代码中手工构造本地化字段校验错误（如检查邮箱已被注册）使用 `ValidationRejection::new_localized`：

<!-- 不编译：业务自定义校验冲突本地化示意 -->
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

内置校验规则与 Fluent Key 映射表（在应用 `locales/<lang>/*.ftl` 中定义同名 Key 即可覆盖内置措辞）：

| Garde / 上传规则 | 规则 `code` | 对应的 Fluent Key | 可用插值参数 |
| --- | --- | --- | --- |
| `length` 下限 / 上限 | `length_min`、`length_max` | `validation-length-min`、`validation-length-max` | `$field`、`$min`、`$max` |
| `range` 下限 / 上限 | `range_min`、`range_max` | `validation-range-min`、`validation-range-max` | `$field`、`$min`、`$max` |
| `pattern`、`contains`、`prefix`、`suffix` | 同名 | `validation-pattern` 等 | `$field`、`$pattern` |
| `email`、`url`、`credit_card`、`phone_number` | 同名 | `validation-email` 等（下划线转 `-`） | `$field`、`$reason` |
| `ip` / `matches` | `ip` / `matches` | `validation-ip` / `validation-matches` | `$field`、`$kind` 或 `$other` |
| `ascii`、`alphanumeric`、`required` | 同名 | `validation-ascii` 等 | `$field` |
| `FileRule::mime` 白名单 | `file_type` | `validation-file-type` | `$field`、`$mime`、`$allowed` |
| `#[garde(custom(..))]` | `custom` | `validation-<函数返回的短横线 id>` | `$field` |

自定义字段显示名与单字段专属文案（嵌套路径 `.` 换 `-` 并剥离数组下标 `[0]`）：

```text
field-email = 电子邮箱
field-items-name = 商品名称
validation-required--items-name = 请为每件商品填写{ $field }
```

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `i18n.dir` | `locales` | Fluent 文案根目录（子目录名为 BCP 47 语言标签，仅 `I18nPlugin` 读取；目录缺失或 FTL 语法错误在预检与启动期直接报错） |
| `i18n.default_locale` | `en` | 兜底默认语言（必须包含在 `i18n.supported` 中；集群内必须一致） |
| `i18n.supported` | `["en"]` | 支持协商的语言列表（环境变量可用逗号分隔如 `KXED__I18N__SUPPORTED=zh-CN,en`；每种语言均须存在对应子目录，集群内必须一致） |

与 `LivecellPlugin` 共存说明：两者读取同一份 `i18n.default_locale` 与 `i18n.supported`，确保页面与 API 对同一请求选出完全一致的语言（若只注册 `LivecellPlugin` 而不注册 `I18nPlugin`，请勿在配置文件中写 `i18n.dir`）。

## 回退链路与指标

文案查找依次按「请求协商语言 -> `i18n.default_locale` -> `en` -> Key 原文」回退（详见 [回退规则](catalog/README.md#回退规则)）：

- 落到最后一步返回 Key 原文时，首次输出 `warn` 日志并累加 `/metrics` 中的 `kxed_i18n_miss_total{locale}`。
- Fluent 插值缺参或函数参数非法时输出安全占位符，并累加 `kxed_i18n_format_error_total`。
