# kxed-plugin-templates

`kxed-plugin-templates` 是官方服务端模板 plugin，用 MiniJinja 从 `templates.dir` 加载模板。`.html`、`.htm` 与 `.xml` 模板自动转义，响应的 `Content-Type` 与转义按同一条模板名规则决定；渲染失败统一返回 500，细节只写日志。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-templates = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `TemplatesPlugin` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `templates` feature 后使用 `kxed::plugins::templates`。开发期需要改模板即生效时，启用 crate feature `autoreload`（facade 为 `templates-autoreload`）。

## 用法

Plugin start 发布 `Templates`。handler 引入 `AppCtxTemplates` 后调用 `ctx.render_template(name, context)`，返回 `Result<Rendered, AppErr>`。`Rendered` 实现 `IntoResponse`，`body()` 与 `into_body()` 取渲染文本，`content_type()` 给出响应类型。可运行、带测试的接线是 [http-features 示例](../../examples/http-features/README.md) 的 `GET /welcome`。

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_templates::{AppCtxTemplates, Rendered, TemplatesPlugin};

async fn home(ctx: AppCtx) -> Result<Rendered, AppErr> {
    ctx.render_template("home.html", serde_json::json!({ "user": "ada" }))
}

let plugin = TemplatesPlugin::new().with_env(|env| {
    env.add_filter("shout", |value: String| value.to_uppercase());
});
```

模板名先去掉 `.j2`、`.jinja`、`.jinja2` 后缀，再按最后一段扩展名（不区分大小写）决定转义与 `Content-Type`，范围覆盖 MiniJinja 默认的转义集合：

| 扩展名 | 自动转义 | `Content-Type` |
| --- | --- | --- |
| `html`、`htm` | HTML | `text/html; charset=utf-8` |
| `xml` | HTML | `application/xml; charset=utf-8` |
| 其他（`txt`、`json` 等） | 不转义 | `text/plain; charset=utf-8` |

`with_env` 注册过滤器、函数与全局变量。转义回调在 `with_env` 之后设置，`set_auto_escape_callback` 在这里不生效，否则转义会和响应类型不一致；模板里仍可用 `{% autoescape %}` 块或 `|safe` 显式改变转义。`templates.autoreload` 开启时，start 先建一次 `Environment` 并启动一个后台线程，它每 250ms 复查一次模板目录，按全部文件的路径与内容判断有没有变化；渲染前只比较这个结果，有变化就重建，每次重建都会再调用一次 `with_env`。保存后至多 250ms 加一次复查的时间，下一次渲染就能看到改动，不依赖文件系统事件。复查对每个文件取一次元数据：长度与修改时间都没变、上次读内容时已静止 2 秒以上的文件沿用上次的内容；刚改过的文件每次都读内容，同一时间戳刻度内的同长度改写也看得出来。复查不在 tokio worker 上，也不占渲染锁；渲染本身仍持锁，同一时刻只渲染一个模板，所以只用于开发，start 时写一条 warn 提示。plugin 的 shutdown（含启动失败的回滚）停止这个线程并等它结束，应用仍持有 `Templates` 时也一样，之后的渲染不再看到改动。

## 错误页

`AppErr` 带 code 时是 JSON，不带时是纯文本。服务端渲染的站点注册 `TemplatesPlugin::new().with_error_pages("errors")`，浏览器请求得到的错误响应就换成模板页面：

| 条件 | 结果 |
| --- | --- |
| 请求 `Accept` 首选 `text/html`（q 值不低于其他任何具体类型，通配不算），响应是 4xx 或 5xx 且不是 `text/html` | 渲染 `errors/<status>.html`，没有时渲染同目录的 `4xx.html` 或 `5xx.html`；状态码与 `Set-Cookie`、`Retry-After`、`WWW-Authenticate` 等头保留，`Content-Type` 改为 `text/html; charset=utf-8` |
| 只写 `*/*`、`application/json` 或没有 `Accept` 的请求（`fetch`、curl、API 客户端） | 原样返回 JSON 或纯文本 |
| handler 自己返回的 HTML（如 `(StatusCode::NOT_FOUND, rendered)`） | 原样返回 |
| 两级模板都不存在，或模板渲染失败 | 原样返回，每个状态码写一次 warn |

模板拿到三个变量：`status`（数字状态码）、`code`（`AppErr` 的 code）与 `request_id`（与响应头 `x-request-id` 相同）；没有 code 的响应（如未匹配路由的 404）不定义 `code`，打印为空，`{% if code %}` 为假。`AppErr` 的 message 不进模板，5xx 的内部原文因此不会出现在页面上；要给用户看的说明写在模板里。

```html
<h1>{{ status }}</h1>
{% if code == "not_found" %}<p>页面不存在。</p>{% endif %}
<p>出错时请把编号 {{ request_id }} 发给我们。</p>
```

替换在最外层的 `HttpStage::ErrorPages` 进行（同一进程只有一个提供者），覆盖 handler 与 extractor 返回的错误、方法不符的 405、没有匹配路由的 404，以及 SecurityPlugin、认证与授权中间件拒绝的 401、403、429 等，SecurityPlugin 的 `security.max_body_bytes` 超限 413 与限流计数后端不可用的 503 也在内层给出，同样换页；经过它的错误响应（换成页面的与原样返回的）都追加 `Vary: Accept`，缓存按 `Accept` 分开存两种表示。host 准入层直接给出的响应不经过它，原样发出：handler panic 的 500、handler 超时的 504、请求体超时的 408、`server.http.max_body_bytes` 超限的 413、过载、请求体预算耗尽与停机的 503，以及维护模式的 503。`router.fallback(handler)` 自己返回 HTML 页面时同样原样发出。

错误页不缓存：每个被替换的响应都渲染一次模板（`request_id` 每次不同），开了 `templates.autoreload` 时渲染还要排队取同一把锁。限流洪水下每个 429 都付这次渲染的 CPU，攻击者发带浏览器 `Accept` 的请求就能让被拒请求比 JSON 拒绝更贵；`errors/429.html` 保持静态、不引用 include 与宏链，可以把这项成本压到一次小模板渲染。

## 表单校验失败后重渲染

`Valid<Form<T>>` 的拒绝固定是 422 JSON，请求体也已读完，拿不回原输入。服务端渲染的表单要带字段错误与原输入重新显示时，参数写 `Form<T>`，在 handler 里调用 garde 的 `validate()`，失败时用 `kxed_core::validation_error` 把报告转成逐条 `FieldViolation`，按字段收成 map，和原输入一起交给模板，返回 422 的 HTML。这样拿到的字段文案是 garde 的英文原文，不经 `I18nPlugin` 改写。只依赖 `kxed` 时开 facade feature `validate` 与 `templates`，写 `use kxed::http::extract::{validation_error, Form};` 与 `use kxed::plugins::templates::AppCtxTemplates;`。

```rust
use axum::response::{IntoResponse, Redirect, Response};
use garde::Validate;
use kxed_core::{validation_error, AppCtx, AppErr, Form, StatusCode};
use kxed_plugin_templates::AppCtxTemplates;
use std::collections::BTreeMap;

#[derive(serde::Deserialize, serde::Serialize, garde::Validate)]
struct Signup {
    #[garde(length(min = 3, max = 32))]
    username: String,
}

async fn signup(ctx: AppCtx, Form(input): Form<Signup>) -> Result<Response, AppErr> {
    let Err(report) = input.validate() else {
        return Ok(Redirect::to("/welcome").into_response());
    };
    let mut errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for violation in validation_error(&report).violations() {
        let messages = errors.entry(violation.field().to_owned()).or_default();
        messages.push(violation.message().to_owned());
    }
    let context = serde_json::json!({ "errors": errors, "old": input });
    let page = ctx.render_template("signup.html", context)?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}
```

模板里用 `{{ old.username }}` 回填输入框，用 `{% for message in errors.username %}` 列出该字段的错误。先重定向再显示（Laravel `back()->withErrors()->withInput()`）时不在这里渲染：校验失败的分支写 `session.flash_input(&input, &validation_error(&report)).await?` 后返回 `Redirect::to("/signup")`，表单页的 GET handler 用 `session.take_input::<Signup>().await?` 取回 `FlashedInput`，把它的 `input` 与 `errors` 作为同样的 `old` 与 `errors` 交给模板，`errors` 的形状与上面收成的 map 相同。`flash_input` 不把名字含 `password` 的字段写进 session，取回时这些字符串字段是空串，其他敏感字段用 `flash_input_except` 列出；当场渲染时同样不要把密码放进 `old`，密码框始终留空。`Session` 来自 session plugin（facade feature `session`），闪存的读出即删与清除时机见 [Session README 的闪存与表单回显](../session/README.md#闪存与表单回显)。

## Config

| key | default | contract |
| --- | --- | --- |
| `templates.dir` | `templates` | 非空路径，相对路径按进程工作目录解析；目录不存在时预检与 start 都失败（`TemplatesPlugin::check_type_config`）；多进程间必须一致 |
| `templates.autoreload` | `false` | `true` 时后台线程每 250ms 按目录内容检查变化，下一次渲染重建 `Environment`；未启用 `autoreload` feature 时预检与 start 都失败 |

环境变量按 `KXED__TEMPLATES__DIR` 这样的双下划线分层。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-templates --open` 生成。
