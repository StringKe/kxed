# 多语言、模板与缓存

根据客户端语言渲染 HTML，验证缓存命中与失效，再接收两条 SSE 通知。

## 配置多语言、模板与缓存

新建 `Cargo.toml`。

```toml
[package]
name = "guide-i18n-templates"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
futures-util = "0.3"
kxed = { version = "0.0.19-alpha", features = ["i18n", "templates", "cache"] }
```

新建 `config/i18n.toml`，声明支持的语言列表（模板默认从 `templates/` 目录读取，缓存默认使用内存后端）。

```toml
supported = ["en", "zh-CN"]
```

## 编写模板渲染、缓存与原生 SSE 接口

新建 `src/web.rs`，结合 `RequestLanguage` 与 `TemplatesPlugin` 渲染带自动 XSS 转义的问候页，并用 `CachePlugin` 实现读穿缓存与主动失效。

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

新建 `src/sse.rs`。用 `Sse` 自定义通知帧，订阅业务数据也可用[流式 Procedure](17-procedure-streams.md)。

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

新建 `src/main.rs`，注册 `I18nPlugin`、`TemplatesPlugin` 与 `CachePlugin`。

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

准备中英文翻译文件和模板，启动服务。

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

预期输出如下。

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

`kxed_locale` 优先于 `Accept-Language`。连续两次查询应命中同一缓存，清除后重新计算。最后两条通知通过 SSE 送达。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 写了 `config/i18n.toml` 或 `templates/` 缺失导致启动被拒 | 漏挂消费插件，或模板目录在当前工作目录下不存在 | 在 `App::new()` 注册 `I18nPlugin::new()` / `TemplatesPlugin::new()`，启动前建好 `locales/` 与 `templates/` |
| 多实例集群启动拦截 `cache` 后端 | 集群模式下默认 `cache.backend = "memory"` 各实例缓存互不相通 | 开启 `cluster-backends` 注册 `RedisPlugin`，配置 `redis.url` 与 `cache.backend = "redis"` |
| 带 `Precognition: true` 的请求仍执行了写库 | handler 入参外层包了 `Result<Valid<..>, _>` 阻碍框架提前拦截 | 直接写 `Valid(Json(input)): Valid<Json<Input>>`（或使用 Procedure） |

继续阅读 [i18n README](../../crates/plugins/docs/I18N.md)、[templates README](../../crates/plugins/docs/TEMPLATES.md)、[cache README](../../crates/plugins/docs/CACHE.md)、[文件上传、静态资源与对象存储](20-files-storage.md)。
