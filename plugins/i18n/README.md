# kxed-plugin-i18n

`kxed-plugin-i18n` 给普通 HTTP/JSON handler 提供多语言文案，不需要 Livecell。应用经 facade feature `i18n` 使用，名字在 `kxed::plugins::i18n` 下。

- `I18nPlugin` 在启动时读取 `i18n.dir` 下的 `<locale>/*.ftl`（[Fluent](https://projectfluent.org/) 语法），提供 `I18n`。
- handler 参数 `RequestLocale` 按 `kxed_locale` cookie、`Accept-Language` 的顺序协商语言，`t` 与 `t_with` 取文案。
- 账户里存了语言偏好时，`RequestLocale::prefer(Some(tag))` 重新协商，偏好排在 cookie 之后、请求头之前。
- 后台任务没有请求，用 `AppCtxI18n::i18n()` 取 `I18n`，按默认语言或自己给的 `LocaleInputs` 取文案。

目录、协商与回退规则由 [`kxed-i18n`](catalog/README.md) 实现，与 Livecell 的 `kxed_locale` cookie 同名，同一浏览器的语言选择在两边一致。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `i18n.dir` | `locales` | 目录树根，相对路径按进程工作目录解析 |
| `i18n.default_locale` | `en` | 协商失败时的语言，也是缺 key 时的回退语言 |
| `i18n.supported` | `[]` | 可协商的语言；为空时取 `dir` 下全部子目录，非空时必须包含默认语言 |

三个键都要在集群内一致。下列情况启动失败，`KXED_CONFIG_CHECK=1` 预检同样失败：目录不存在，子目录名不是 BCP 47 标签，FTL 有语法错误或重复定义，`supported` 里的语言没有目录，默认语言不在集合里。

## 写法

```rust
use axum::http::StatusCode;
use kxed_core::AppErr;
use kxed_plugin_i18n::{MessageArg, RequestLocale};

async fn greeting(locale: RequestLocale) -> String {
    locale.t("greeting")
}

async fn room(locale: RequestLocale) -> Result<String, AppErr> {
    let room = MessageArg::from("lobby");
    Err(AppErr::new(StatusCode::NOT_FOUND, locale.t_with("room-not-found", &[("room", room)]))
        .with_code("room_not_found"))
}
```

`locales/zh-CN/main.ftl`：

```text
greeting = 你好
room-not-found = 房间 { $room } 不存在
```

查找顺序是协商出的语言、默认语言、key 本身。最后一步按 locale 计入 `Catalog::missing_total`，每个 locale 第一次缺 key 时写一条 warn。

响应内容随 `Accept-Language` 与 cookie 变化，经过共享缓存时由应用在响应上加 `Vary: Accept-Language, Cookie`。

没有注册 `I18nPlugin` 时，`RequestLocale` 返回 500，code 是 `state_missing`。

完整示例见 [examples/http-features](../../examples/http-features/README.md) 的 `GET /greeting`。
