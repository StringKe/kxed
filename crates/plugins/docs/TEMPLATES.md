# 渲染服务端模板

[官方插件](README.md)

用 MiniJinja 渲染 HTML、XML 或纯文本。`.html`、`.htm` 和 `.xml` 默认自动转义。表单与多语言见[模板教程](../../../docs/guide/21-i18n-templates.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["templates", "i18n"] }
```

默认从应用工作目录下的 `templates` 读取模板。第一个示例只用 `templates` 特性，后续翻译示例需要配合 [I18nPlugin](I18N.md)。要更改模板根目录，在应用配置中设置 `dir`。

```toml
# config/templates.toml
dir = "templates"
```

在模板目录下新建 `home.html`。

```html
<!doctype html>
<html lang="zh-CN">
  <body><h1>欢迎，{{ user }}</h1></body>
</html>
```

注册 `TemplatesPlugin::new()`，在路由中调用 `ctx.render_template`。访问 `GET /` 应看到「欢迎，Ada」。如果启动报目录不存在，先核对程序的工作目录，也可以把模板[编入可执行文件](#单二进制嵌入式模板)。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::templates::{Rendered, TemplatesPlugin};
use kxed::prelude::*;
use kxed::serde_json::json;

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

## 模板变量和内置函数

通过 `ctx.render_template` 或 `ctx.render_template_block` 渲染时，`TemplatesPlugin` 将请求信息写入 `kxed`。下表列出需要的特性。身份、会话、翻译和特性开关还要有相应的插件与请求上下文。模板根据身份决定显示哪些元素，处理提交的服务端接口仍需做[授权检查](AUTHZ.md)。

| 能力类别 | 所需 feature | 注入键 / 内建函数与安全边界 |
| --- | --- | --- |
| 请求路径 | `templates` | `kxed.path`：当前请求路径，便于导航高亮与回跳地址拼接 |
| 多语言与 RTL | `i18n` | `kxed.locale`、`kxed.dir`（`ltr`/`rtl`）、`kxed.is_rtl`、`kxed.locales`；`t(key, args?)` 经共享 `Catalog` 翻译（自动兼容 `i18n-db` 动态覆盖），缺失安全回退原 key |
| 登录身份 | `auth` | `kxed.user`（脱敏 `{ id, actor_type, roles }`，不泄露凭据或会话 ID）、`is_authenticated()`、`has_role(role)` |
| 功能开关 | `settings` | `feature_enabled(name)` 读取内存快照。缺少插件或快照时返回 `false` |
| 会话与闪存 | `session` / `auth-session` | `kxed.csrf_token`、`kxed.flash`、`kxed.old`：只读透传 CSRF 令牌、闪存提示与上次输入，不消费闪存、不触发写库 |
| CSRF 表单域 | `templates` | `csrf_field()`：输出经 HTML 属性转义的 `<input type="hidden" name="_csrf" value="...">`，无令牌时返回空串 |
| 命名路由 | `templates` | `route(name, params?)`：桥接 `AppCtx::route_url` 生成命名路由相对路径，缺路由或参数时明确报错 |
| 静态资源指纹 | `templates` | `asset_url(path)`：读取 `AppState` 中由 `static_files.mounts` 扫描生成的 `AssetManifest`（或通过 `TemplatesPlugin::with_asset_manifest` 传入的指纹表），返回 `/static/app.css?h=<8hex>`；未配置或未命中时原样返回 |

模板内置函数是同步的。`feature_enabled` 读取快照，其他[动态配置](SETTINGS.md)可在处理函数内异步读取后，只把页面需要的非敏感值传给模板。

下面的布局假设应用已经注册对应的命名路由、翻译和认证能力。使用 `safe` 的 `page_head` 应当来自可信的服务端 HTML 生成逻辑，不要直接放入用户输入。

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
    <a href="{{ route('admin.dashboard') }}">{{ t("nav-admin") }}</a>
  {% endif %}
  <form method="post" action="{{ route('orders.create') }}">
    {{ csrf_field() }}
    <button type="submit">{{ t("action-submit") }}</button>
  </form>
</body>
</html>
```

### 自定义请求级上下文扩展点

用 `with_request_context` 在每次渲染时为 `kxed` 追加变量。下面的值在模板里通过 `{{ kxed.request_id }}` 读取，缺少请求上下文时不写入。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::templates::TemplatesPlugin;

let plugin = TemplatesPlugin::new().with_request_context(|ctx, map| {
    if let Some(request) = ctx.request_context() {
        map.insert("request_id".into(), kxed::serde_json::json!(request.request_id()));
    }
});
```

合并规则见[上下文实现](../src/templates/request_ctx/merge.rs)。建议传入对象或 `null`。当调用方传入 `kxed` 对象时，显式指定的字段优先，插件只补缺少的字段。如果顶层传数组或标量，或者把 `kxed` 设成字符串，自动字段无法按对象合并。

## 渲染页面、表单和错误页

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
    ctx.render_template_block("orders/index.html", "rows", kxed::serde_json::json!({ "items": [] }))
}
```

### 单二进制嵌入式模板

随程序一起发布的模板可以用 `with_embedded`、`with_embedded_map` 或 `with_embedded_templates` 注册。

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

配置内嵌模板后，启动预检允许 `templates.dir` 不存在。默认使用内嵌版本，即使本地也有同名文件。开发时同时开启 `templates-autoreload` 特性和 `templates.autoreload = true`，存在磁盘目录时优先读磁盘。缺少特性却打开配置会导致预检失败。见[插件测试](../src/templates/plugin_tests.rs)。

### 错误页

注册 `TemplatesPlugin::new().with_error_pages("errors")` 后，浏览器请求按 `Accept` 偏好选择响应。首选 HTML 且请求进入错误页处理阶段时，先在 `errors` 下查找对应状态码的模板，例如 `404.html`，再找 `4xx.html` 或 `5xx.html`。客户端需要 JSON 时显式发送 `Accept: application/json`。

```html
<h1>{{ status }}</h1>
{% if code == "not_found" %}<p>您访问的页面不存在。</p>{% endif %}
<p>请求追踪号：{{ request_id }}</p>
```

错误页只接收 `status`、可用的 `code` 与 `request_id`，不注入内部错误消息。转换后保留原状态码、`Set-Cookie`、`Retry-After` 和 `WWW-Authenticate` 等响应头，追加 `Vary: Accept`。

如果某个错误仍返回 JSON，先看请求的 `Accept`、目标模板是否存在、渲染是否成功。由请求准入层提前返回的错误也可能跳过错误页阶段，例如请求体超限或停机拒绝新请求。

### 多站点模板命名空间与品牌错误页

同一进程承载多个品牌或子域名时，可通过 `templates.toml` 的 `[sites.<namespace>]` 或插件方法绑定站点模板，在路由的 `SitePolicy` 里选用对应命名空间和错误页目录。

```toml
# config/templates.toml
dir = "templates"

[sites.brand-a]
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

| 场景 | 查找规则 |
| --- | --- |
| HTTP 请求 | `ctx.render_template` 和 `ctx.render_template_block` 从当前站点策略读取命名空间。直接用 `Templates::render` 或 `render_block` 可以读取请求作用域里的站点名，但需要调用方自行提供模板变量 |
| 后台任务 | 用 `Templates::render_for_site` 或 `render_block_for_site` 显式指定命名空间 |
| 已登记站点缺少某个模板 | `fallback_to_default` 默认开启，回退基础模板。设为 `false` 可以禁止该站点缺失模板时的回退 |
| 命名空间为空或没有登记 | [渲染器](../src/templates/render.rs)使用基础环境。依赖站点隔离时，先检查策略拼写和注册是否一致 |

品牌错误页按[目标目录顺序](../src/templates/error_pages.rs)查找。路由指定错误目录时，先查站点内的该目录，再查基础环境下的同名目录。之后依次查站点配置的错误目录、站点内的全局错误目录和基础环境的全局错误目录。每个目录内先试精确状态码，再试类别。

### 表单校验失败后重渲染

表单校验失败时，可用 `TemplateFormErrors` 将 `garde::Report`、`AppErr` 或 `ValidationRejection` 转成按字段索引的错误。用 `first(field)`、`has(field)`、`get(field)` 读取。下面只回显用户名，含密码、验证码的表单应先剔除敏感字段。需要重定向后再显示错误时，使用 [Session 闪存与表单回显](SESSION.md#闪存与表单回显)。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::http::response::{IntoResponse, Redirect, Response};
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

## 配置

| 配置项 | 默认值 | 作用 |
| --- | --- | --- |
| `templates.dir` | `templates` | 模板根目录路径（未配置嵌入式模板且目录不存在时预检与启动直接报错；多实例集群内必须一致） |
| `templates.autoreload` | `false` | 设为 `true` 时后台线程每 250ms 扫描目录变更并在下次渲染前自动重建模板环境（需开启 `templates-autoreload` 特性，仅限本地开发使用）；同时配置嵌入式模板与磁盘目录时，开启且目录存在则优先从磁盘热重载，否则走嵌入式模板 |
| `templates.sites` | `{}` | 按站点命名空间映射的 `SiteTemplatesConfig` 集合（`templates.toml` 的 `[sites.<namespace>]`），包含可选 `dir`、`error_pages` 与 `fallback_to_default`（默认 `true`） |
