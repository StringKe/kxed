# 服务端模板

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

基于 MiniJinja 提供 PHP / Blade 风格的服务端 HTML / XML / 文本模板 SSR：默认对 `.html`、`.htm` 与 `.xml` 开启防 XSS 自动转义，自动注入请求级 `kxed` 上下文、多语言 `t()` 与官方插件只读桥接，支持局部块刷新、单二进制嵌入式模板、表单校验回显与全站 4xx/5xx 错误页。实战教程见 [多语言、模板与缓存](../../../docs/guide/21-i18n-templates.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `templates` 特性（开发期热重载改开 `templates-autoreload`；按需配合 `i18n`、`auth`、`authz`、`auth-session`、`security`、`features` 自动激活桥接）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["templates", "i18n"] }
```

在应用配置文件中指定模板目录（默认即为 `"templates"`；使用单二进制嵌入时可省略磁盘目录）：

```toml
[templates]
dir = "templates"
```

在模板目录下新建 `home.html` 后，注册 `TemplatesPlugin::new()` 并在路由中调用 `ctx.render_template` 返回 HTML 响应：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::templates::{Rendered, TemplatesPlugin};
use kxed::prelude::*;
use serde_json::json;

async fn home(ctx: AppCtx) -> Result<Rendered, AppErr> {
    ctx.render_template("home.html", json!({ "user": "Ada" }))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(TemplatesPlugin::new())
        .routes(|router| {
            router.route("/", get(home));
        })
        .run()
        .await
}
```

## PHP/Blade 风格自动上下文与官方插件桥接

`TemplatesPlugin` 在 `HttpStage::ApplicationHooks` 只读捕获当前请求的公开元信息并自动注入 `kxed` 命名空间，调用方在 `render_template` 显式传入的同名键始终优先。各官方插件桥接严格按 Cargo feature 编译隔离，未开启时零额外依赖：

| 能力类别 | 所需 feature | 注入键 / 内建函数与安全边界 |
| --- | --- | --- |
| 请求路径 | `templates` | `kxed.path`：当前请求路径，便于导航高亮与回跳地址拼接 |
| 多语言与 RTL | `i18n` | `kxed.locale`、`kxed.dir`（`ltr`/`rtl`）、`kxed.is_rtl`、`kxed.locales`；`t(key, args?)` 经共享 `Catalog` 翻译（自动兼容 `i18n-db` 动态覆盖），缺失安全回退原 key |
| 登录身份 | `auth` | `kxed.user`（脱敏 `{ id, actor_type, roles }`，不泄露凭据或会话 ID）、`is_authenticated()`、`has_role(role)` |
| 角色权限 | `authz` | `has_permission(perm)`、`can(perm)`：基于当前登录主体的只读 RBAC 权限判定，不触发写库 |
| 特性灰度 | `features` | `feature_enabled(name)`：无阻塞读取 `Features` 内存快照按主体评估灰度开关，不在模板内 `block_on` |
| 会话与闪存 | `session` / `auth-session` | `kxed.csrf_token`、`kxed.flash`、`kxed.old`：只读透传 CSRF 令牌、闪存提示与上次输入，不消费闪存、不触发写库 |
| CSRF 表单域 | `templates` | `csrf_field()`：输出经 HTML 属性转义的 `<input type="hidden" name="_csrf" value="...">`，无令牌时返回空串 |
| 命名路由 | `templates` | `route(name, params?)`：桥接 `AppCtx::route_url` 生成命名路由相对路径，缺路由或参数时明确报错 |
| 静态资源指纹 | `templates` | `asset_url(path)`：读取 `AppState` 中由 `static_files.mounts` 扫描生成的 `AssetManifest`（或通过 `TemplatesPlugin::with_asset_manifest` 传入的指纹表），返回 `/static/app.css?h=<8hex>`；未配置或未命中时原样返回 |

动态配置插件 `settings` 属于异步强类型查询，为避免在同步模板函数里阻塞 Tokio 运行时，请通过 handler 或 `with_request_context` 显式传入非敏感视图，切勿在模板内同步阻塞查询。

模板内可直接按 HTML 方向、语言切换器、鉴权与 CSRF 组织布局：

```html
<!doctype html>
<html lang="{{ kxed.locale }}" dir="{{ kxed.dir }}">
<head>{{ page_head | safe }}</head>
<body>
  <nav>
    {% for lang in kxed.locales %}
      <a href="{{ route('home') }}?lang={{ lang }}">{{ lang }}</a>
    {% endfor %}
  </nav>
  <h1>{{ t("greeting", { name: user }) }}</h1>
  {% if is_authenticated() and has_role("admin") %}
    <a href="{{ route('admin.dashboard') }}">{{ t("nav.admin") }}</a>
  {% endif %}
  <form method="post" action="{{ route('orders.create') }}">
    {{ csrf_field() }}
    <button type="submit">{{ t("action.submit") }}</button>
  </form>
</body>
</html>
```

### 自定义请求级上下文扩展点

业务或第三方插件可通过 `TemplatesPlugin::with_request_context` 按 `&AppCtx` 为每次渲染追加只读上下文键值（同样遵循调用方显式传参优先）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::templates::TemplatesPlugin;

let plugin = TemplatesPlugin::new().with_request_context(|ctx, map| {
    map.insert("app_env".into(), serde_json::json!(ctx.env()));
});
```

## 核心用法

### 模板渲染与自定义过滤器

可通过 `.with_env(|env| ..)` 注册自定义 MiniJinja 过滤器、全局函数与常量：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};

async fn home(ctx: AppCtx) -> Result<Rendered, AppErr> {
    ctx.render_template("home.html", serde_json::json!({ "user": "ada" }))
}

let plugin = TemplatesPlugin::new().with_env(|env| {
    env.add_filter("shout", |value: String| value.to_uppercase());
});
```

模板扩展名（先剥离可选的 `.j2` / `.jinja` / `.jinja2` 后缀）同时决定自动转义策略与响应 `Content-Type`（不可在 `with_env` 中覆盖转义回调，防止 HTML 内容以未转义形式下发）：

| 最终扩展名 | 自动转义策略 | 响应 `Content-Type` |
| --- | --- | --- |
| `.html`、`.htm` | 开启 HTML 转义 | `text/html; charset=utf-8` |
| `.xml` | 开启 HTML/XML 转义 | `application/xml; charset=utf-8` |
| 其他（`.txt` 等） | 不转义 | `text/plain; charset=utf-8` |

### 局部块渲染（HTMX / Turbo 局部刷新）

使用 `ctx.render_template_block(name, block, data)`（底层对应 `Templates::render_block`）仅渲染模板中的指定 `{% block ... %}` 片段，同时保留自动转义、`Content-Type` 与 `kxed` 自动上下文注入；若请求的 block 不存在，返回 500 `AppErr::wiring`（对外脱敏为 `internal error`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::templates::{AppCtxTemplates, Rendered};
use kxed::prelude::*;

async fn list_rows(ctx: AppCtx) -> Result<Rendered, AppErr> {
    ctx.render_template_block("orders/index.html", "rows", serde_json::json!({ "items": [] }))
}
```

### 单二进制嵌入式模板

生产部署希望单可执行文件零外部文件依赖时，可用 `with_embedded`、`with_embedded_map` 或 `with_embedded_templates(EmbeddedTemplates::from_static(..))` 将模板在编译期嵌入二进制：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::templates::{EmbeddedTemplates, TemplatesPlugin};

const EMBEDDED: &[(&str, &str)] = &[
    ("layout.html", "<!doctype html><body>{% block body %}{% endblock %}</body>"),
    ("home.html", "{% extends 'layout.html' %}{% block body %}<h1>{{ title }}</h1>{% endblock %}"),
];

let plugin = TemplatesPlugin::new().with_embedded(EMBEDDED);
let _custom = TemplatesPlugin::new().with_embedded_templates(EmbeddedTemplates::from_static(EMBEDDED));
```

配置嵌入式模板后，`config check` 与启动预检不再强制要求磁盘 `templates.dir` 存在；当本地开发目录存在且开启 `templates-autoreload` 与 `templates.autoreload = true` 时，仍自动走磁盘热重载。

### 错误页

传统服务端渲染站点调用 `TemplatesPlugin::new().with_error_pages("errors")` 后，当浏览器页面请求（`Accept` 首选 `text/html`）触发 4xx 或 5xx 错误时，自动在 `HttpStage::ErrorPages` 将默认 JSON 错误体替换为 `templates/errors/<status>.html`（不存在则回退渲染 `4xx.html` 或 `5xx.html`），API 与 `fetch` 请求仍原样返回 JSON：

```html
<h1>{{ status }}</h1>
{% if code == "not_found" %}<p>您访问的页面不存在。</p>{% endif %}
<p>请求追踪号：{{ request_id }}</p>
```

- **安全脱敏与响应头保留**：模板仅注入 `status`、`code` 与 `request_id` 三个变量（不注入内部 `message`，防止泄露 5xx 堆栈或内部信息），并完整保留原响应的状态码、`Set-Cookie`、`Retry-After`、`WWW-Authenticate` 及追加 `Vary: Accept`。建议保持 `errors/429.html` 简洁无复杂嵌套，降低限流拦截时的渲染开销。
- **宿主底层直返豁免**：进程级 panic 500、请求超时 504/408、宿主级 `server.http.max_body_bytes` 413 与停机/维护模式 503 由底层准入层直接返回，不经过模板替换。

### 多站点模板命名空间与品牌错误页

同一进程承载多个品牌或子域名时，可通过 `[templates.sites.<namespace>]` 或代码链式方法为各站点绑定独立模板目录与嵌入式集合，并在路由上通过 `SitePolicy` 声明当前站点的模板命名空间与品牌错误页目录：

```toml
[templates]
dir = "templates"

[templates.sites.brand-a]
dir = "templates/brand-a"
error_pages = "brand-a-errors"
fallback_to_default = true
```

<!-- 不编译：多站点模板命名空间与品牌错误页绑定示意 -->
```rust,ignore
use kxed::plugins::templates::{EmbeddedTemplates, TemplatesPlugin};
use kxed::prelude::*;

let templates = TemplatesPlugin::new()
    .with_error_pages("errors")
    .with_site_dir("brand-a", "templates/brand-a")
    .with_site_fallback("brand-a", true)
    .with_site_embedded("brand-b", EmbeddedTemplates::from_static(&[("home.html", "<h1>B</h1>")]));

let policy = SitePolicy::new()
    .with_template_namespace("brand-a")
    .with_error_pages_dir("brand-a-errors");
```

- **自动路由感知与显式渲染**：`ctx.render_template`、`Templates::render` 与 `Templates::render_block` 自动读取当前请求 `SitePolicy.template.namespace` 对应的站点环境，共享全局 `with_env` 过滤器、全局变量与内建函数；后台任务或跨站点渲染可调用 `Templates::render_for_site` 与 `render_block_for_site` 显式指定命名空间。
- **回退与热重载**：`SiteTemplatesConfig.fallback_to_default` 默认为 `true`，站点目录未命中时自动回退基础模板目录；设为 `false` 则严格隔离。开启 `templates-autoreload` 时各站点目录均支持热重载，并在停机 `shutdown` 时统一停止全部 watch 线程。
- **品牌错误页优先级**：命中站点策略的浏览器错误响应按「`SitePolicy.template.error_pages` -> `[templates.sites.<namespace>].error_pages` -> 站点命名空间下的全局 `error_pages` -> 基础默认错误页」顺序逐级探测。

### 表单校验失败后重渲染

HTML 表单校验失败需回显字段错误与原输入时，使用 `TemplateFormErrors` 将 `garde::Report`、`AppErr` 或 `ValidationRejection` 聚合为按字段索引的映射（支持 `.first(field)`、`.has(field)`、`.get(field)`，也可搭配 `Session::flash_input` 走 PRG 重定向，见 [Session 闪存与表单回显](SESSION.md#闪存与表单回显)）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::response::{IntoResponse, Redirect, Response};
use garde::Validate;
use kxed_core::{AppCtx, AppErr, Form, StatusCode};
use kxed_plugins::templates::{AppCtxTemplates, TemplateFormErrors};

#[derive(serde::Deserialize, serde::Serialize, garde::Validate)]
struct Signup {
    #[garde(length(min = 3, max = 32))]
    username: String,
}

async fn signup(ctx: AppCtx, Form(input): Form<Signup>) -> Result<Response, AppErr> {
    let Err(report) = input.validate() else {
        return Ok(Redirect::to("/welcome").into_response());
    };
    let errors = TemplateFormErrors::from_validation(&report);
    let page = ctx.render_template("signup.html", serde_json::json!({ "errors": errors, "old": input }))?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, page).into_response())
}
```

## Config

| key | default | contract |
| --- | --- | --- |
| `templates.dir` | `templates` | 模板根目录路径（未配置嵌入式模板且目录不存在时预检与启动直接报错；多实例集群内必须一致） |
| `templates.autoreload` | `false` | 设为 `true` 时后台线程每 250ms 扫描目录变更并在下次渲染前自动重建模板环境（需开启 `templates-autoreload` 特性，仅限本地开发使用）；同时配置嵌入式模板与磁盘目录时，开启且目录存在则优先从磁盘热重载，否则走嵌入式模板 |
| `templates.sites` | `{}` | 按站点命名空间映射的 `SiteTemplatesConfig` 集合（`[templates.sites.<namespace>]`），包含可选 `dir`、`error_pages` 与 `fallback_to_default`（默认 `true`） |
