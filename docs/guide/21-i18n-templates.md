# 多语言、模板与缓存

本篇在一个应用里集成 Fluent 多语言协商、MiniJinja HTML 模板渲染、`CachePlugin` 读穿缓存与原生 SSE 事件流。涵盖页面渲染、自动转义、缓存失效与长连接推送的常用写法。

## 配置多语言、模板与缓存

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)。

第 1 步，新建 `Cargo.toml`，启用多语言、模板、缓存特性并引入 `futures-util` 构造原生 SSE 流：

```toml
[package]
name = "guide-i18n-templates"
version = "0.0.15-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
futures-util = "0.3"
kxed = { version = "0.0.15-alpha", features = ["i18n", "templates", "cache"] }
```

第 2 步，新建 `config/i18n.toml`，声明支持的语言列表（模板默认从 `templates/` 目录读取，缓存默认使用内存后端）：

```toml
supported = ["en", "zh-CN"]
```

## 编写模板渲染、缓存与原生 SSE 接口

第 3 步，新建 `src/web.rs`，结合 `RequestLanguage` 与 `TemplatesPlugin` 渲染带自动 XSS 转义的问候页，并用 `CachePlugin` 实现读穿缓存与主动失效：

```rust
use kxed::plugins::i18n::{MessageArg, RequestLanguage};
use kxed::plugins::templates::Rendered;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct ComputeCount(AtomicU64);

#[derive(Serialize, Deserialize)]
pub(crate) struct Stats {
    key: String,
    computed: u64,
}

/// 协商请求语言后交由 MiniJinja 渲染 HTML，模板自动执行 XSS 转义。
pub(crate) async fn greeting_page(
    ctx: AppCtx,
    language: RequestLanguage,
    Path(name): Path<String>,
) -> Result<Rendered, AppErr> {
    let text = language.t_with("greeting", &[("name", MessageArg::from(name))]);
    ctx.render_template(
        "greeting.html",
        kxed::serde_json::json!({
            "locale": language.locale().to_string(),
            "text": text,
        }),
    )
}

/// 读穿缓存：命中时直接返回缓存 JSON，未命中时执行闭包计算并写回 60 秒。
pub(crate) async fn stats(ctx: AppCtx, Path(key): Path<String>) -> Result<Json<Stats>, AppErr> {
    let cache_key = format!("stats:{key}");
    let stats = ctx
        .cache()?
        .get_or_compute_json(cache_key, Duration::from_secs(60), || async {
            let computed = ctx.require_state::<ComputeCount>()?.0.fetch_add(1, Ordering::Relaxed) + 1;
            Ok::<_, AppErr>(Stats { key: key.clone(), computed })
        })
        .await?;
    Ok(Json(stats))
}

pub(crate) async fn invalidate_stats(ctx: AppCtx, Path(key): Path<String>) -> Result<StatusCode, AppErr> {
    ctx.cache()?.invalidate(&format!("stats:{key}")).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

第 4 步，新建 `src/sse.rs`，用原生 `kxed::http::sse::Sse` 返回自定义格式的 Server-Sent Events 流（业务实时推送优先用 [流式 Procedure](17-procedure-streams.md)，需要完全自控帧格式时再使用原生 `Sse`）：

```rust
use futures_util::stream;
use kxed::http::sse::{Event, Sse};
use kxed::prelude::*;
use std::convert::Infallible;

pub(crate) async fn notices(ctx: AppCtx) -> impl kxed::axum::response::IntoResponse {
    let events = stream::iter([
        Ok::<_, Infallible>(Event::default().event("notice").data("ready")),
        Ok::<_, Infallible>(Event::default().event("notice").data("maintenance at noon")),
    ]);
    Sse::new(&ctx, events)
}
```

第 5 步，注册 `I18nPlugin`、`TemplatesPlugin` 与 `CachePlugin`，写 `src/main.rs`：

```rust
mod sse;
mod web;

use kxed::plugins::cache::CachePlugin;
use kxed::plugins::i18n::I18nPlugin;
use kxed::plugins::templates::TemplatesPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(web::ComputeCount::default())
        .plugin(I18nPlugin::new())
        .plugin(TemplatesPlugin::new())
        .plugin(CachePlugin::new())
        .routes(|router| {
            router
                .route("/greeting/{name}", get(web::greeting_page))
                .route("/stats/{key}", get(web::stats))
                .route("/stats/{key}/invalidate", post(web::invalidate_stats))
                .route("/events", get(sse::notices));
        })
        .run()
        .await
}
```

## 验证

先准备中英文 Fluent 翻译文件与 HTML 模板，再启动服务：

```bash exec
mkdir -p locales/en locales/zh-CN templates
printf 'greeting = Hello, { $name }\n' > locales/en/main.ftl
printf 'greeting = 你好，{ $name }\n' > locales/zh-CN/main.ftl
printf '<p lang="{{ locale }}">{{ text }}</p>\n' > templates/greeting.html
```

```bash run
cargo run
```

测试按 `Accept-Language` 与 `kxed_locale` cookie 协商语言并渲染转义 HTML、缓存命中与失效重算，以及原生 SSE 事件流：

```bash exec
curl --fail --silent -H 'accept-language: en;q=0.5, zh-CN' http://127.0.0.1:8080/greeting/Ada; echo
curl --fail --silent -H 'accept-language: zh-CN' --cookie 'kxed_locale=en' 'http://127.0.0.1:8080/greeting/%3Cb%3EAda%3C%2Fb%3E'; echo
curl --fail --silent http://127.0.0.1:8080/stats/home; echo
curl --fail --silent http://127.0.0.1:8080/stats/home; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/stats/home/invalidate
curl --fail --silent http://127.0.0.1:8080/stats/home; echo
curl --fail --silent http://127.0.0.1:8080/events | grep -E '^(event|data):'
```

预期输出：

```text output
<p lang="zh-CN">你好，Ada</p>
<p lang="en">Hello, &lt;b&gt;Ada&lt;&#x2f;b&gt;</p>
{"key":"home","computed":1}
{"key":"home","computed":1}
204
{"key":"home","computed":2}
event: notice
data: ready
event: notice
data: maintenance at noon
```

- 前 2 行验证语言协商优先读取 `kxed_locale` cookie，且 MiniJinja 将 `<b>Ada</b>` 自动转义为安全实体。
- 中间 4 行验证首次调用 `/stats/home` 计算并缓存 `1`，第二次命中缓存仍返 `1`，失效后重算递增为 `2`。
- 后 4 行验证原生 SSE 推送两条 `notice` 事件帧。

## 进阶用法速查

| 能力 | 关键用法 | 注意事项 |
| --- | --- | --- |
| 模板直调多语言与 RTL | 模板直接用 `t("key", { name })`、`kxed.locale`、`kxed.dir`、`kxed.is_rtl`、`kxed.locales` | 经共享 `Catalog` 走请求语言并自动兼容 `i18n-db` 动态覆盖，无需在 handler 手动拼接翻译与方向 |
| 模板内建安全与路由函数 | `csrf_field()`、`route("name", params)`、`TemplateFormErrors::from_validation(&report)` | `csrf_field()` 自动转义隐藏域；表单校验失败用 `TemplateFormErrors` 按字段聚合错误直接回显 |
| 局部块刷新与单二进制嵌入 | `ctx.render_template_block("page.html", "rows", data)`、`TemplatesPlugin::new().with_embedded(..)` | 适配 HTMX/Turbo 局部替换；嵌入后生产零外部模板文件，本地开 `templates-autoreload` 仍走热重载 |
| 官方插件只读桥接与扩展 | `kxed.user`、`is_authenticated()`、`has_role()`、`has_permission()`、`can()`、`feature_enabled()` | 按 Cargo feature 隔离，只读不写库且 `kxed.user` 脱敏；自定义键值用 `with_request_context`，异步 `settings` 由 handler 传入 |
| 多语言与校验文案 | `RequestLanguage` 按语言 Cookie（默认 `<slug>_locale`，回退 `kxed_locale`）-> 偏好 -> `Accept-Language` 协商 | `switch_cookie_auto` 自动按 HTTP/HTTPS 设置 `Secure`；`Valid<..>` 与 Procedure 的 422 自动翻译字段文案（见 [i18n README](../../crates/plugins/docs/I18N.md)） |
| 模板热重载与错误页 | 开发期开 `templates-autoreload` 设 `templates.autoreload = true` | `.with_error_pages("errors")` 可为浏览器请求渲染 HTML 错误页，API 仍返回 JSON（见 [templates README](../../crates/plugins/docs/TEMPLATES.md)） |
| 多 Host 模板与分层词库 | `SitePolicy::with_template_namespace` / `with_error_pages_dir` / `with_locale_catalog` | 配合 `[templates.sites.*]`、`[i18n.sites.*]` 与 `ctx.site_i18n()` 实现按域名隔离模板、品牌错误页与站点优先词库回退 |
| 标签失效与多实例缓存 | `cache.tags(&["user:7"]).invalidate()`、`get_or_compute_stale` | 多实例集群须开启 `cache-redis`（或 `cluster-backends`）、注册 `RedisPlugin` 并设 `cache.backend = "redis"`（见 [cache README](../../crates/plugins/docs/CACHE.md)） |
| 原生 SSE 停机与失效 | `Sse::new(&ctx, stream)` 自动响应停机排空与登录撤销 | 停机发 `kxed.drain` 指导重连，令牌注销自动发 `kxed.unauthorized` 结束流（见 [SPEC 的 SSE](../SPEC.md#server-sent-events-与长响应)） |
| 内容协商与提前校验 | `Accepts::negotiate(&[..])`、`accepts_markdown`、请求头 `Precognition: true` | `Valid<..>` 收到 `Precognition: true` 校验通过直接返 204 不执行 handler |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 写了 `config/i18n.toml` 或 `templates/` 缺失导致启动被拒 | 漏挂消费插件，或模板目录在当前工作目录下不存在 | 在 `App::new()` 注册 `I18nPlugin::new()` / `TemplatesPlugin::new()`，启动前建好 `locales/` 与 `templates/` |
| 多实例集群启动拦截 `cache` 后端 | 集群模式下默认 `cache.backend = "memory"` 各实例缓存互不相通 | 开启 `cluster-backends` 注册 `RedisPlugin`，配置 `redis.url` 与 `cache.backend = "redis"` |
| 带 `Precognition: true` 的请求仍执行了写库 | handler 入参外层包了 `Result<Valid<..>, _>` 阻碍框架提前拦截 | 直接写 `Valid(Json(input)): Valid<Json<Input>>`（或使用 Procedure） |

## 参考

- [i18n README](../../crates/plugins/docs/I18N.md) 与 [templates README](../../crates/plugins/docs/TEMPLATES.md)：格式化、校验本地化与自定义过滤器
- [cache README](../../crates/plugins/docs/CACHE.md)：标签失效、分布式互斥锁、Webhook 去重与排行榜
- [文件上传、静态资源与对象存储](20-files-storage.md)：流式附件上传、静态目录与 S3 对象存储
