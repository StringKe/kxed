# 多语言、模板与缓存

根据客户端语言渲染 HTML，验证缓存命中与失效，再接收两条 SSE 通知。

## 配置多语言、模板与缓存

新建 `Cargo.toml`。

```toml
[package]
name = "guide-i18n-templates"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
futures-util = "0.3"
kxed = { version = "0.0.19-alpha", features = ["i18n", "templates", "cache"] }
```

新建 `config/i18n.toml`，声明支持的语言列表（模板默认从 `templates/` 目录读取，缓存默认使用内存后端）。

```toml
supported = ["en", "zh-CN"]
```

## 编写模板渲染、缓存与原生 SSE 接口

新建 `src/web.rs`。`RequestLanguage` 选择翻译，`greeting.html` 在输出文本时转义 HTML。统计接口把每次重新计算得到的序号写入缓存。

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

pub(crate) async fn notices(ctx: AppCtx) -> impl kxed::http::response::IntoResponse {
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

另开终端连续执行以下命令。使用新进程，在 60 秒的缓存有效期内完成统计请求，期间不要访问其他统计键。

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

## 判断是哪一层出了错

### 语言和页面转义

第一次请求把英文权重降到 0.5，未指定权重的中文优先。第二次请求仍声明中文，但带上了英文 Cookie，结果应为 `lang="en"`。若看到中文，检查 Cookie 是否随请求送达。本例没有设置应用标识，使用默认的 `kxed_locale`。

第二次传入的姓名解码后是 `<b>Ada</b>`。响应源文中应出现 `&lt;b&gt;`，浏览器把它当作文本显示。若姓名变成粗体，检查模板是否仍使用 `.html` 扩展名，以及是否手动跳过了转义。

### 缓存失效

`computed` 记录本进程执行计算闭包的总次数。第一次读 `home` 得到 1，第二次读仍为 1，说明直接复用了缓存。删除请求返回 204 后，下一次应从 1 变为 2，随后再查仍为 2。若失效前就变了，检查有效期、其他键的请求和两次请求是否落到同一实例。

示例缓存的是统计结果，没有缓存问候页。实际缓存页面时，键要包含语言、租户和用户可见范围。主动失效接口也要限制访问权限。

### SSE 事件

`/events` 为每次请求创建只含两条通知的流。收到 `ready` 和 `maintenance at noon` 后连接正常结束。再次请求会从第一条重新发送。若业务需要断线期间的补发，参阅[带游标的订阅](../../crates/plugins/docs/RELIABLE-PUSH.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 写了 `config/i18n.toml` 或 `templates/` 缺失导致启动被拒 | 漏挂消费插件，或模板目录在当前工作目录下不存在 | 在 `App::new()` 注册 `I18nPlugin::new()` / `TemplatesPlugin::new()`，启动前建好 `locales/` 与 `templates/` |
| 多实例集群启动拦截 `cache` 后端 | 集群模式下默认 `cache.backend = "memory"` 各实例缓存互不相通 | 开启 `cluster-backends` 注册 `RedisPlugin`，配置 `redis.url` 与 `cache.backend = "redis"` |
| 网页只能看到最后一起出现的通知 | 示例是立即发完的有限流，命令还经过了 `grep` | 测试有延迟的事件时用 `curl -N` 直接看原始帧，再检查代理是否缓冲响应 |

继续阅读 [i18n README](../../crates/plugins/docs/I18N.md)、[templates README](../../crates/plugins/docs/TEMPLATES.md)、[cache README](../../crates/plugins/docs/CACHE.md)、[文件上传、静态资源与对象存储](20-files-storage.md)。
