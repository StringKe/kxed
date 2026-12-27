# 用 Fly 搭建文章后台

先在本机运行 `newsroom`，再把存储换成 SQLite，验证租户登录。

| 阶段 | 从这里开始 | 完成时能看到什么 |
| --- | --- | --- |
| 内存版 | [建工程](#1-工程骨架) · [写页面](#3-文章首页与入口) · [检查结果](#4-跑起来) | 首页显示 3 篇文章，其中 1 篇已发布。重启会还原数据 |
| 数据库版 | [配置和迁移](#7-登录账户与租户) · [验证登录](#验证) | `alice` 登录后只能访问自己所属租户的文章 |
| 可选功能 | [成员管理](#可选的成员用户和租户管理页) · [单点登录](#跨应用统一登录态sso) · [反向代理](#部署到反向代理之后) | 按项目需要接入 |

准备好 [Rust 工具链](../../../README.md#快速开始)，保留本机 8080 端口。示例使用 `kxed` 主包。[独立包的导入路径](../README.md#分层与-feature)另列。

## 1. 工程骨架

新建 `newsroom` 目录，进入目录后创建 `src` 和 `assets`。编译前需写完样式表和四个 Rust 文件。

`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-fly"] }
```

## 2. assets/app.css

```css
/* 主色换成 teal 色阶，档位与 color.css 的 .kxed-color-teal 相同：实心 teal-9，文字 --kxed-teal-text。
   深浅两档共用同一条声明，light-dark() 按 color-scheme 选值。 */
.kxed-fly {
  --kxed-primary: var(--kxed-teal-9);
  --kxed-primary-hover: color-mix(in srgb, var(--kxed-teal-9) 88%, black);
  --kxed-primary-fg: var(--kxed-white);
  --kxed-primary-text: var(--kxed-teal-text);
  --kxed-primary-light: light-dark(color-mix(in srgb, var(--kxed-teal-6) 10%, transparent), color-mix(in srgb, var(--kxed-teal-6) 15%, transparent));
  --kxed-primary-light-hover: light-dark(color-mix(in srgb, var(--kxed-teal-6) 12%, transparent), color-mix(in srgb, var(--kxed-teal-6) 20%, transparent));
  --kxed-primary-light-color: var(--kxed-teal-text);
  --kxed-primary-outline-hover: light-dark(color-mix(in srgb, var(--kxed-teal-6) 5%, transparent), color-mix(in srgb, var(--kxed-teal-4) 5%, transparent));
  --kxed-ring: var(--kxed-primary);
  --kxed-focus-outline: 2px solid var(--kxed-ring);
}
```

应用在编译时嵌入样式。要更换主色，同时覆盖 `.kxed-fly` 内的悬停色和 [焦点色](LIVECELL.md#主题-token)。

## 3. 文章、首页与入口

### 第 1 步：数据存取层 `src/store.rs`

预置 3 篇文章。每个读写方法都接收租户名，内存版固定用 `"public"`。换数据库后可以沿用资源页。

新建 `src/store.rs`：

```rust
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::sdui::Viewer;
use kxed::serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};

const PUBLIC: &str = "public";

pub(crate) struct Article {
    pub(crate) title: String,
    pub(crate) status: String,
    pub(crate) body: String,
}

#[derive(Default)]
struct Data {
    rows: Vec<Value>,
    next_id: i64,
}

/// 页面共享同一份数据，创建组件时不重置记录。
#[derive(Clone, Default)]
pub(crate) struct Store(Arc<Mutex<Data>>);

impl Store {
    pub(crate) fn seed() -> Self {
        let store = Self::default();
        for (title, status, body) in [
            ("Ship the admin panel", "published", "Panel skeleton, navigation and one resource."),
            ("Draft the release notes", "draft", "Collect the changes worth announcing."),
            ("Interview the on-call team", "draft", "Ask what breaks most often."),
        ] {
            store.insert(PUBLIC, Article {
                title: title.to_owned(),
                status: status.to_owned(),
                body: body.to_owned(),
            });
        }
        store
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.0.lock().expect("article data")
    }

    fn insert(&self, tenant: &str, article: Article) -> i64 {
        let mut data = self.data();
        data.next_id += 1;
        let id = data.next_id;
        data.rows.push(json!({
            "id": id,
            "tenant": tenant,
            "title": article.title,
            "status": article.status,
            "body": article.body,
        }));
        id
    }

    /// 公开演示里每个访客都在 `public` 租户；返回 `None` 表示这个 viewer 不属于任何租户。
    pub(crate) async fn tenant(&self, _viewer: &Viewer) -> Result<Option<String>, ResourceError> {
        Ok(Some(PUBLIC.to_owned()))
    }

    pub(crate) async fn list(&self, tenant: &str) -> Result<Vec<Value>, ResourceError> {
        let data = self.data();
        Ok(data.rows.iter().filter(|row| row["tenant"] == tenant).cloned().collect())
    }

    /// 首页读数用的计数，`status` 为 `None` 时数全部文章。
    pub(crate) async fn count(&self, tenant: &str, status: Option<&str>) -> Result<u64, ResourceError> {
        let data = self.data();
        let matching = data
            .rows
            .iter()
            .filter(|row| row["tenant"] == tenant && status.is_none_or(|status| row["status"] == status))
            .count();
        Ok(matching as u64)
    }

    pub(crate) async fn find(&self, tenant: &str, id: i64) -> Result<Option<Value>, ResourceError> {
        let data = self.data();
        Ok(data
            .rows
            .iter()
            .find(|row| row["tenant"] == tenant && row["id"] == id)
            .cloned())
    }

    pub(crate) async fn create(&self, tenant: &str, article: Article) -> Result<i64, ResourceError> {
        Ok(self.insert(tenant, article))
    }

    /// 返回是否改到了行；不在本租户的 id 与不存在的 id 一样返回 `false`。
    pub(crate) async fn update(&self, tenant: &str, id: i64, article: Article) -> Result<bool, ResourceError> {
        let mut data = self.data();
        let Some(row) = data
            .rows
            .iter_mut()
            .find(|row| row["tenant"] == tenant && row["id"] == id)
        else {
            return Ok(false);
        };
        row["title"] = json!(article.title);
        row["status"] = json!(article.status);
        row["body"] = json!(article.body);
        Ok(true)
    }

    pub(crate) async fn delete(&self, tenant: &str, id: i64) -> Result<bool, ResourceError> {
        let mut data = self.data();
        let before = data.rows.len();
        data.rows.retain(|row| !(row["tenant"] == tenant && row["id"] == id));
        Ok(data.rows.len() != before)
    }
}
```

### 第 2 步：文章资源页 `src/articles.rs`

用 `ResourceContract` 声明表格列、表单、访问权限和数据读写方法。Fly 据此生成列表、新建、详情和编辑页。

新建 `src/articles.rs`：

```rust
use crate::store::{Article, Store};
use kxed::plugins::livecell::fly::{ResourceAccess, ResourceContract, ResourceError};
use kxed::plugins::livecell::sdui::{
    cell_text, MemoryRecords, PageLanguage, RecordPage, RecordSource, Rule, Schema, Select,
    SelectOption, Table, TableQuery, TableState, TextColumn, TextInput, Textarea, Viewer,
};
use kxed::serde_json::Value;

#[derive(Clone)]
pub(crate) struct Articles {
    store: Store,
}

impl Articles {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }

    async fn tenant(&self, viewer: &Viewer) -> Result<String, ResourceError> {
        self.store
            .tenant(viewer)
            .await?
            .ok_or_else(|| ResourceError::denied("Select a tenant you belong to"))
    }
}

fn article(data: &Value) -> Article {
    Article {
        title: cell_text(data.get("title")),
        status: cell_text(data.get("status")),
        body: cell_text(data.get("body")),
    }
}

fn not_found() -> ResourceError {
    ResourceError::not_found("Article not found")
}

fn title_field() -> TextInput {
    TextInput::make("title")
        .label("Title")
        .rule(Rule::required())
        .rule(Rule::min_length(3))
        .trim()
        .live()
}

fn status_field() -> Select {
    Select::make("status")
        .label("Status")
        .options([
            SelectOption::new("draft", "Draft"),
            SelectOption::new("published", "Published"),
        ])
        .value("draft")
        .live()
}

fn body_field() -> Textarea {
    Textarea::make("body").label("Body").rows(6u16).live()
}

impl ResourceContract for Articles {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Article".to_string()
    }

    fn plural_label() -> String {
        "Articles".to_string()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("title").sortable().searchable())
            .column(TextColumn::make("status").badge().sortable())
            .column(TextColumn::make("body").limit(60))
            .searchable()
            .search_placeholder("Search title or body")
    }

    fn form() -> Schema {
        Schema::new()
            .component(title_field())
            .component(status_field())
            .component(body_field())
    }

    async fn access(&self, viewer: &Viewer, id: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        let Some(tenant) = self.store.tenant(viewer).await? else {
            return Ok(ResourceAccess::none());
        };
        match id {
            None => Ok(ResourceAccess::all()),
            Some(id) => match self.store.find(&tenant, *id).await? {
                Some(_) => Ok(ResourceAccess::all()),
                None => Err(not_found()),
            },
        }
    }

    /// 每次取数都读一次当前数据，写操作之后的查询立刻反映新数据。
    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let tenant = self.tenant(viewer).await?;
        let rows = self.store.list(&tenant).await?;
        Ok(MemoryRecords::new(rows).searchable(["title", "body"]).load(query).await?)
    }

    async fn find(&self, viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let tenant = self.tenant(viewer).await?;
        self.store.find(&tenant, *id).await?.ok_or_else(not_found)
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<i64, ResourceError> {
        let tenant = self.tenant(viewer).await?;
        self.store.create(&tenant, article(data)).await
    }

    async fn update(&self, viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
        let tenant = self.tenant(viewer).await?;
        match self.store.update(&tenant, *id, article(data)).await? {
            true => Ok(()),
            false => Err(not_found()),
        }
    }

    async fn delete(&self, viewer: &Viewer, id: &i64) -> Result<(), ResourceError> {
        let tenant = self.tenant(viewer).await?;
        match self.store.delete(&tenant, *id).await? {
            true => Ok(()),
            false => Err(not_found()),
        }
    }
}
```

`update(viewer, id, data)` 收到的 `data` 只包含本次允许提交的脱水字段：隐藏（`.visible(false)`）、只读（`.readonly()`）、禁用（`.disabled()`）、未填新值的敏感/密码字段，以及未声明在当前编辑表单里的字段都会省略。若存储层按整个嵌套对象或整条记录落库（例如整列写回一个 JSON 对象），不要直接用 `data` 覆盖原对象，否则会被省略的旧值清掉；应在服务端先读出原记录（必要时连同乐观锁版本一起核对），再把 `data` 里出现且允许修改的键合并进去：

<!-- 不编译：在服务端与原记录合并后再整对象写回，避免隐藏/只读/禁用/敏感旧值丢失 -->
```rust,ignore
async fn update(&self, viewer: &Viewer, id: &i64, data: &Value) -> Result<(), ResourceError> {
    let tenant = self.tenant(viewer).await?;
    let mut current = self.store.find(&tenant, *id).await?.ok_or_else(not_found)?;
    if let (Some(dst), Some(src)) = (
        current.get_mut("profile").and_then(Value::as_object_mut),
        data.get("profile").and_then(Value::as_object),
    ) {
        for key in ["name", "note"] {
            if let Some(value) = src.get(key) {
                dst.insert(key.to_owned(), value.clone());
            }
        }
        if let Some(pin) = src.get("pin").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            dst.insert("pin_hash".to_owned(), Value::String(hash_pin(pin)));
        }
    }
    self.store.replace(&tenant, *id, current).await
}
```

这里用 `MemoryRecords` 在内存中搜索和分页。文章较多时让 [SeaOrmStore](FLY.md#可选-seaorm-数据服务) 在数据库分页。若业务表有 `created_at` 列并在表格里加上 `.sortable()`，后台列表会自动按创建时间倒序展示（详见[全局默认值与默认排序](FLY.md#全局默认值与默认排序)）。

已接入 [Cedar](../../plugins/docs/AUTHZ.md) 时，在 `access` 中把策略声明的查看、修改和删除动作传给 `record_access`。

<!-- 不编译：应用提供 find 方法、实现 AccessResource 的 Post 和三个对应动作 -->
```rust,ignore
async fn access(&self, viewer: &Viewer, id: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
    let Some(id) = id else {
        return Ok(ResourceAccess::none().allow(ResourceOperation::List).allow(ResourceOperation::Create));
    };
    let post = self.find(viewer, id).await?;
    self.app.record_access(viewer, &post, "view", "update", "delete").await
}
```

### 第 3 步：仪表盘首页 `src/home.rs`

首页实现 `DashboardContract`。每张统计卡片实现 `DashboardWidget`，页面打开后并发取数。

新建 `src/home.rs`：

```rust
use crate::store::Store;
use kxed::plugins::livecell::fly::{
    DashboardContract, DashboardWidget, DashboardWidgets, ResourceError, WidgetData,
};
use kxed::plugins::livecell::sdui::{PageLanguage, Stat, StatWidget, Viewer};
use std::time::SystemTime;

pub(crate) struct Home {
    store: Store,
}

impl Home {
    pub(crate) fn new(store: Store) -> Self {
        Self { store }
    }
}

impl DashboardContract for Home {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Dashboard".to_string()
    }

    fn description(_page: &impl PageLanguage) -> Option<String> {
        Some("Articles in this newsroom.".to_string())
    }

    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        Some("Refresh".to_string())
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new().widget(ArticleCounts(self.store.clone()))
    }
}

struct ArticleCounts(Store);

struct Counts {
    total: u64,
    published: u64,
}

impl DashboardWidget for ArticleCounts {
    type Data = Counts;
    type Widget = StatWidget;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Counts>, ResourceError> {
        let Some(tenant) = self.0.tenant(viewer).await? else {
            return Err(ResourceError::denied("This account has no newsroom"));
        };
        let total = self.0.count(&tenant, None).await?;
        let published = self.0.count(&tenant, Some("published")).await?;
        Ok(WidgetData::new(Counts { total, published }).with_updated_at(SystemTime::now()))
    }

    fn build(&self, counts: Option<&Counts>) -> StatWidget {
        let card = StatWidget::make().heading("Articles");
        let Some(counts) = counts else {
            return card;
        };
        card.stat(Stat::number("All articles", counts.total))
            .stat(Stat::number("Published", counts.published))
    }
}
```

[单卡状态](FLY.md#卡片状态映射与并发预算)由各自的加载结果决定。

| `load` 返回值 | 卡片在页面上的显示效果 |
| --- | --- |
| `Ok(WidgetData::new(data))` | 正常显示统计数字（查出 0 就显示 0），右上角按浏览器时区显示更新时间 |
| `Ok(WidgetData::empty())` | 显示「暂无数据」，适合尚未产生统计项的新租户 |
| `Err`（`Denied` 或 `NotFound`） | 显示无权限或不存在提示，不显示数字，也不出重试按钮 |
| `Err`（`Failed` / `Unconfirmed`）或超 5 秒（`WIDGET_LOAD_TIMEOUT`） | 显示加载失败或超时，带单卡 `Retry` 按钮；手动刷新失败时保留上次旧读数并标过期 |
| `Err`（`Invalid` 或 `Conflict`） | 撤下旧读数，显示具体业务错误文案与 `Retry` 按钮 |

### 第 4 步：组装入口 `src/main.rs`

用 `Panel::new` 把首页和文章资源挂到根路径。

`src/main.rs` 的完整内容是：

```rust
mod articles;
mod home;
mod store;

use kxed::plugins::livecell::fly::{Panel, PanelAccess};
use kxed::plugins::livecell::sdui::{Brand, Viewer};
use kxed::plugins::livecell::{style, Layout, LivecellPlugin};
use kxed::prelude::*;
use std::sync::Arc;

struct PublicDemoAccess;

impl PanelAccess for PublicDemoAccess {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        // 此示例只有公开的临时文章；生产应用必须查询真实权限，见第 7 节。
        Ok(true)
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let store = store::Store::seed();
    let articles = articles::Articles::new(store.clone());
    let plugin = LivecellPlugin::new().with_layout(Layout::new().with_styles([style!(file: "assets/app.css")]));
    Panel::new("newsroom", "/", Arc::new(PublicDemoAccess))
        .brand(Brand::make("Newsroom").url("/"))
        .dashboard("/", move || home::Home::new(store.clone()))
        .resource(articles)
        .register(&plugin.runtime())?;
    App::new().plugin(plugin).run().await
}
```

## 4. 跑起来

在 `newsroom` 目录启动服务。

```bash run
cargo run
```

另开终端核对首页、列表和不存在的文章。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/articles
curl --silent http://127.0.0.1:8080/articles | grep -o 'Ship the admin panel' | head -n 1
curl --silent http://127.0.0.1:8080/articles/999 | grep -o 'Back to Articles' | head -n 1
```

预期前两项返回 200。最后一项检查错误页中能否返回列表。

```text output
200
200
Ship the admin panel
Back to Articles
```

在浏览器打开 `http://127.0.0.1:8080/`。

1. 核对 `All articles` 为 3、`Published` 为 1。点 `Refresh` 更新计数。
2. 打开 `Articles`，搜索 `Ship the admin panel`。只应剩下匹配的文章。清空搜索，点标题列切换排序。刷新和打开详情再返回时，检查列表是否保留条件。
3. 点 `New Article`，先填两字标题，提交后应在标题旁看到错误。改成合法标题并补全表单后保存，用新标题搜索并打开记录。
4. 在编辑页页头点删除。先取消确认，核对文章还在。再次删除并确认，回到列表搜索同一标题，应看不到这篇文章。

切到窄屏再看列表，行操作会随卡片布局折叠。需要把状态列改成可操作的开关或下拉框时，按[列动作与权限](FLY.md#列表动作列自动桥接与折叠布局)把控件绑定到已经授权的动作。

### 把界面切换成中文或多语言

在 `config/i18n.toml` 配置 `supported = ["en", "zh-CN"]` 和 `default_locale = "zh-CN"`。内置按钮、分页和账户页使用中文。

把业务标签写入 `.ftl` 文件，编译成 `static MESSAGES: LazyLock<Builtin>`，再调用 `LivecellPlugin::new().with_messages(&MESSAGES)?`。HTTP API 也需要这些文案时，按 [fly-tenant](../../../examples/fly-tenant/README.md) 注册 `I18nPlugin`。

| 业务文案所在位置 | 调用方法 |
| --- | --- |
| 表格列名、表单字段 label、输入提示、品牌名 | `MESSAGES.label(key)` |
| 页面标题 `heading`、提交按钮、角色名、成功提示条 | `Text::msg(key)` |
| 数据层返回的业务报错 | `ResourceError::translated(kind, MESSAGES.message(key))` |
| `localized_label`、`localized_plural_label`、`record_label` | `MESSAGES.text(page, key)` |
| 自定义组件生命周期内取字符串 | `MESSAGES.text(&ctx, key)`（`render` 内可用 `ctx.t(key)`） |
| 普通 HTTP 接口 / 后台任务无请求入口 | 接口加 `language: RequestLanguage` 调 `MESSAGES.text(&language, key)`；后台任务调 `MESSAGES.text(&ctx.livecell()?.language(locale), key)` |

## 5. 四个页面各自要什么

| 页面 | 路由 | 需要提供的业务逻辑 |
| --- | --- | --- |
| 列表 | `/articles` | `list` 或 `records` 取数，按表与行分别执行 `access` |
| 新建 | `/articles/create` | 用 `form` 收集数据，校验后调 `create` |
| 详情 | `/articles/{id}` | `find` 读取文章，`record_label` 返回标题 |
| 编辑 | `/articles/{id}/edit` | `find` 填入初值，校验后调 `update` |

[默认实现](FLY.md#默认派生方法速查)可以从表单生成列和详情。需要额外能力时查[乐观锁](FLY.md#乐观锁)、[行操作](FLY.md#自定义动作)、[批量事务](FLY.md#批量写入)、[导入导出](FLY.md#导出与导入)或[回收站](FLY.md#回收站)。

多个资源可以分组放在[侧栏](FLY-DESIGN.md#panel-与导航)。

<!-- 不编译：Panel 链的片段，Articles 与 Tags 是应用自己的 Resource -->
```rust,ignore
use kxed::plugins::livecell::fly::{Layout, Panel};

Panel::new("newsroom", "/", access)
    .dashboard("/", Home::default)
    .group("Content", |panel| panel.resource(articles).resource(tags))
    .layout(Layout::mix().tabs_bar())
```

表单外的接口也可以调用 `Validator`。写入时遇到唯一键冲突，用 `ResourceError::conflict(msg).on_field(name)` 将错误显示在对应字段。

<!-- 不编译：在资源方法中使用表单定义、待校验数据与当前用户 -->
```rust,ignore
ResourceError::validate(&Validator::from_schema(Self::form()), data, viewer)?;
```

请求已确定语言时，调用本地化版本。

<!-- 不编译：同一资源方法中的本地化校验，language 由应用提供 -->
```rust,ignore
ResourceError::validate_localized(&Validator::from_schema(Self::form()), data, viewer, &language)?;
```

## 6. 生命周期与部署

- 同步 `render` 只渲染已取得的数据。在 `mount`、`event`、`info` 或 `query` 中按可信 `Viewer` 的租户查询。
- 首次挂载、页面跳转、断线重挂都会执行 `mount`。一次性写操作只在 `MountReason::Initial` 执行，或使用幂等键。
- 多实例共用上传存储并同步静态文件。文件字段配置 `verify_token`。见[集群示例](../../../examples/livecell-cluster/README.md)与[部署要求](LIVECELL.md#84-部署硬约束)。

### 服务端事件驱动页面自动刷新

要在发货后自动刷新订单页，自定义 `LiveComponent` 需在 `mount` 中订阅当前租户的[主题](LIVECELL.md#topic-订阅)，并在 `info` 中重新查订单。[默认的 `info`](../src/live/component.rs) 会调用 `skip_render()`。只发布消息，Fly 的内置 `ListPage` 不会自动刷新。

下面的 `self.orders.list(viewer)` 由应用实现，异步返回 `LiveResult<Vec<Order>>`。每次查询都要校验当前用户的权限，只返回该租户下可见的订单。页面从组件的 `rows` 字段渲染列表。

<!-- 不编译：自定义订单组件的两个方法，订单服务和 rows 字段由应用提供 -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    let tenant = ctx.viewer().tenant()
        .ok_or_else(|| LiveError::forbidden("orders require a tenant"))?;
    self.rows = self.orders.list(ctx.viewer()).await?;
    ctx.subscribe(format!("orders:{tenant}"));
    Ok(())
}

async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
    let tenant = ctx.viewer().tenant()
        .ok_or_else(|| LiveError::forbidden("orders require a tenant"))?;
    if !message.is("order.shipped") || message.topic != format!("orders:{tenant}") {
        ctx.skip_render();
        return Ok(());
    }
    self.rows = self.orders.list(ctx.viewer()).await?;
    Ok(())
}
```

发货成功后，后端事件处理函数向同一主题发通知。页面只需要知道订单有变化，消息正文可以留空。

<!-- 不编译：OrderShipped 是应用定义的发货事件，tenant 是订单所属租户 -->
```rust,ignore
#[on(OrderShipped)]
async fn refresh_orders(ctx: &AppCtx, event: OrderShipped) -> Result<(), AppErr> {
    let topic = format!("orders:{}", event.tenant);
    if let Err(error) = ctx.livecell()?.publish(&topic, "order.shipped", ()).await {
        kxed::tracing::warn!(%error, %topic, "order pages were not refreshed");
    }
    Ok(())
}
```

用两个租户分别打开订单页。给其中一个租户发货，只有对应的页面应更新。发布失败时检查日志，手动刷新可重新查询订单。

## 7. 登录、账户与租户

先停止内存版服务。保留文章页、首页和 CSS，替换依赖、存储和入口。新地址为 `/t/{tenant}/articles`，未登录的浏览器会跳转到 `/account/login`。

下面会在本地创建数据库并回滚一次演示表。只在新建的 `newsroom` 目录操作。

### 依赖与配置

改用 SQLite、SeaORM 和账户插件。`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-fly-seaorm", "seaorm-sqlite", "seaorm-migration", "security"] }
```

将本地 HTTP 例外放在 `config/environments/local/`。生产环境设 `KXED_ENV=production` 并使用 HTTPS。

本地直连开发设来源 IP 策略为 `peer`，新建 `config/environments/local/security.toml`：

```toml
[trusted_proxy]
policy = "peer"
```

仅为本机 HTTP 调试关闭 Cookie 的 `Secure` 属性。新建 `config/environments/local/session.toml`。

```toml
[cookie]
secure = false
```

指定 SQLite 数据库文件（服务进程与命令行工具在同一目录下共用该文件），新建 `config/database.toml`：

```toml
url = "sqlite://newsroom.sqlite?mode=rwc"
max_connections = 8
```

开启 SQLite WAL，让运维命令与服务共享数据库。新建 `config/environments/local/database.toml`。

```toml
sqlite_journal_mode = "wal"
```

配置手机验证器扫码显示的签发方名称，新建 `config/fly.toml`：

```toml
[accounts]
totp_issuer = "newsroom"
```

演示密钥仅供本地使用。上线前通过 `KXED__APP__KEY` 注入[独立密钥](../../../deploy/README.md#密钥生成)。新建 `config/environments/local/app.toml`。

```toml
key = "ZmVkY2JhOTg3NjU0MzIxMGZlZGNiYTk4NzY1NDMyMTBmZWRjYmE5ODc2NTQzMjEwZmVkY2JhOTg3NjU0MzIxMA=="
```

### 表与迁移

迁移和插件共用 `AccountTables`。先合入账户迁移，再建文章表。用 `DemoSeeder` 添加[演示数据](../../../docs/guide/06-migrations.md#演示数据)。认证和会话表由账户插件创建。

新建 `src/db.rs`：

```rust
use crate::store::entity as article;
use kxed::plugins::livecell::fly::seaorm::AccountTables;
use kxed::plugins::livecell::FlyAccountPlugin;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::{Seed, Seeder};
use kxed::prelude::AppErr;

/// 演示文章所属的租户；租户本身用 `fly tenant create` 建出。
pub(crate) const TENANT: &str = "acme";

/// 演示文章的标题、状态与正文，由 `DemoSeeder` 写入。
const SEED: [(&str, &str, &str); 3] = [
    ("Ship the admin panel", "published", "Panel skeleton, navigation and one resource."),
    ("Draft the release notes", "draft", "Collect the changes worth announcing."),
    ("Interview the on-call team", "draft", "Ask what breaks most often."),
];

pub(crate) fn account_tables() -> AccountTables {
    AccountTables::with_prefix("newsroom_account").expect("valid account table prefix")
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = FlyAccountPlugin::migrations(account_tables());
        migrations.push(Box::new(CreateArticles));
        migrations
    }
}

struct CreateArticles;

impl MigrationName for CreateArticles {
    fn name(&self) -> &str {
        "m20261006_000001_create_articles"
    }
}

#[async_trait]
impl MigrationTrait for CreateArticles {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(article::Entity)).await
    }

    /// `migrate down` 只回滚实现了 `down` 的迁移；文章表连同其中的文章一起删除。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(article::Entity).to_owned()).await
    }
}

pub(crate) struct DemoSeeder;

/// `db seed` 每运行一次写入一份；三篇在同一个写事务里，任一条失败时全部回滚。
impl Seeder for DemoSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        for (title, status, body) in SEED {
            article::ActiveModel {
                tenant_id: Set(TENANT.to_owned()),
                title: Set(title.to_owned()),
                status: Set(status.to_owned()),
                body: Set(body.to_owned()),
                ..Default::default()
            }
            .insert(db)
            .await?;
        }
        Ok(())
    }
}
```

### 按租户存取

沿用内存版的方法签名。`member_role_of` 复核当前成员资格，查询、更新和删除都要加 `Column::TenantId.eq(tenant)`。

`src/store.rs` 的完整内容是：

```rust
use kxed::plugins::livecell::fly::{into_resource_error, ResourceError};
use kxed::plugins::livecell::sdui::Viewer;
use kxed::plugins::livecell::FlyAccounts;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder,
};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

pub(crate) mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "newsroom_articles")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
        pub status: String,
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity, Model};

pub(crate) struct Article {
    pub(crate) title: String,
    pub(crate) status: String,
    pub(crate) body: String,
}

#[derive(Clone)]
pub(crate) struct Store {
    db: DatabaseConnection,
    accounts: Arc<FlyAccounts>,
}

fn row(model: Model) -> Value {
    json!({ "id": model.id, "title": model.title, "status": model.status, "body": model.body })
}

impl Store {
    pub(crate) fn new(db: DatabaseConnection, accounts: Arc<FlyAccounts>) -> Self {
        Self { db, accounts }
    }

    pub(crate) async fn tenant(&self, viewer: &Viewer) -> Result<Option<String>, ResourceError> {
        let role = self.accounts.member_role_of(viewer).await.map_err(into_resource_error)?;
        Ok(role.and(viewer.tenant()).map(str::to_owned))
    }

    pub(crate) async fn list(&self, tenant: &str) -> Result<Vec<Value>, ResourceError> {
        let models = Entity::find()
            .filter(Column::TenantId.eq(tenant))
            .order_by_asc(Column::Id)
            .all(&self.db)
            .await?;
        Ok(models.into_iter().map(row).collect())
    }

    pub(crate) async fn count(&self, tenant: &str, status: Option<&str>) -> Result<u64, ResourceError> {
        let mut query = Entity::find().filter(Column::TenantId.eq(tenant));
        if let Some(status) = status {
            query = query.filter(Column::Status.eq(status));
        }
        Ok(query.count(&self.db).await?)
    }

    pub(crate) async fn find(&self, tenant: &str, id: i64) -> Result<Option<Value>, ResourceError> {
        let model = Entity::find_by_id(id)
            .filter(Column::TenantId.eq(tenant))
            .one(&self.db)
            .await?;
        Ok(model.map(row))
    }

    pub(crate) async fn create(&self, tenant: &str, article: Article) -> Result<i64, ResourceError> {
        let model = ActiveModel {
            tenant_id: Set(tenant.to_owned()),
            title: Set(article.title),
            status: Set(article.status),
            body: Set(article.body),
            ..Default::default()
        }
        .insert(&self.db)
        .await?;
        Ok(model.id)
    }

    pub(crate) async fn update(&self, tenant: &str, id: i64, article: Article) -> Result<bool, ResourceError> {
        let result = Entity::update_many()
            .set(ActiveModel {
                title: Set(article.title),
                status: Set(article.status),
                body: Set(article.body),
                ..Default::default()
            })
            .filter(Column::Id.eq(id))
            .filter(Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await?;
        Ok(result.rows_affected > 0)
    }

    pub(crate) async fn delete(&self, tenant: &str, id: i64) -> Result<bool, ResourceError> {
        let result = Entity::delete_many()
            .filter(Column::Id.eq(id))
            .filter(Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await?;
        Ok(result.rows_affected > 0)
    }
}
```

### 注册插件和面板

用 `FlyAccountPlugin::seaorm` 注册账户路由和数据库会话。它已提供 `SessionPlugin` 和 `AuthPlugin`。启用 `Tenancy::Multi`，在 `with_panels` 中登记面板。

`src/main.rs` 的完整内容是：

```rust
mod articles;
mod db;
mod home;
mod store;

use kxed::plugins::livecell::fly::{account::Tenancy, Panel};
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{style, FlyAccountPlugin, Layout, LivecellPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let livecell = LivecellPlugin::new().with_layout(Layout::new().with_styles([style!(file: "assets/app.css")]));
    let pages = livecell.runtime();
    let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/articles", db::account_tables())?
        .with_tenancy(Tenancy::Multi)
        .with_panels(move |ready| {
            let store = store::Store::new(ready.connection(), ready.accounts());
            let articles = articles::Articles::new(store.clone());
            Panel::new("newsroom", "/t/{tenant}", ready.accounts())
                .tenant_parameter("tenant")
                .brand(Brand::make("Newsroom"))
                .dashboard("/", move || home::Home::new(store.clone()))
                .resource(articles)
                .register(&pages)?;
            Ok(())
        });
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<db::Migrator>(MigrationLock::new("newsroom.migrations"))
                .seed::<db::DemoSeeder>(),
        )
        .bundle(accounts)
        .run()
        .await
}
```

### 可选的成员、用户和租户管理页

需要管理页时再改入口。沿用 [fly-tenant 的授权器](../../../examples/fly-tenant/src/roles.rs)，业务租户的 `admin` 管本租户成员，`ops` 租户的 `operator` 管全站用户与租户。[查看完整入口](../../../examples/fly-tenant/src/main.rs)。

<!-- 不编译：在上文 main 中替换账户插件的配置，roles 由应用提供 -->
```rust,ignore
let authorizer = roles::TenantAuthorizer::default();
let authz_install = authorizer.clone();
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/articles", db::account_tables())?
    .with_tenancy(Tenancy::Multi)
    .with_role_labels(roles::role_labels())
    .with_tenant_login_home("ops", "/t/ops/users")?
    .with_authorizer(std::sync::Arc::new(authorizer))
    .with_panels(move |ready| {
        let accounts = ready.accounts();
        authz_install.install(accounts.clone());
        let store = store::Store::new(ready.connection(), accounts.clone());
        let articles = articles::Articles::new(store.clone());
        let members = accounts.members_resource()?.with_role_options::<roles::BusinessRoles>();
        let users = accounts.users_resource()?;
        let tenants = accounts.tenants_resource()?.with_initial_role(roles::ADMIN);
        Panel::new("newsroom", "/t/{tenant}", accounts)
            .tenant_parameter("tenant")
            .brand(Brand::make("Newsroom"))
            .dashboard("/", move || home::Home::new(store.clone()))
            .resource(articles)
            .resource(members)
            .resource(users)
            .resource(tenants)
            .register(&pages)?;
        Ok(())
    });
```

`with_initial_role` 指定创建租户时首位成员的角色。省略它或传入无效的角色名时，获授权的用户只能查看租户列表和详情，直接提交创建请求也会被拒绝。

`with_role_labels` 设置菜单中显示的名称，`with_role_options` 限制成员页的选项。授权仍由[应用策略](FLY.md#内置成员页与用户管理页)决定。

按示例的授权规则创建运维账号后，登录 `ops` 可在 `/t/ops/users` 开户，在 `/t/ops/tenants` 创建租户。

```bash
./newsroom fly tenant create ops Operations
./newsroom fly user create olivia
./newsroom fly member add ops olivia --role operator
```

### 自定义邀请接口与自助注册

`admin_of` 校验登录身份和凭据范围，并为审计绑定操作者。应用还需校验目标租户、邀请者的角色和可授予的角色。[邀请接口](../../../examples/fly-tenant/src/invite.rs)在查找目标用户前完成这些检查。

<!-- 不编译：members.invite 的函数片段，input 是 InviteMember -->
```rust,ignore
let viewer = ctx.viewer()?;
let accounts = ctx.fly_accounts()?;
let admin = accounts.admin_of(&viewer).await?;
if viewer.tenant() != Some(input.tenant.as_str())
    || !roles::may_manage_members(&input.tenant, accounts.member_role_of(&viewer).await?.as_deref())
{
    return Err(AppErr::forbidden().with_code("fly_account_denied"));
}
if !roles::BUSINESS_ROLES.contains(&input.role.as_str()) {
    return Err(AppErr::unprocessable("role must be admin or member").with_code("fly_invalid_role"));
}
let user = admin.require_user_id(&input.username).await?;
admin.add_member_in_tenant(user, &input.tenant, &input.role).await?;
```

需要[自助注册](FLY.md#自助注册)时，加 `.with_registration()` 启用 `/account/register`。自建 JSON 路由要登记到 `auth.anonymous_paths`。

<!-- 不编译：handler 主体片段，可编译完整版见 examples/fly-tenant/src/signup.rs -->
```rust,ignore
let accounts = ctx.fly_accounts()?;
let id = accounts.register(&session, ctx.client_ip(), &signup.username, &signup.password).await?;
```

扩展阅读包括[模拟登录](FLY.md#模拟登录)、[队列与死信](FLY.md#队列页与死信页)、[请求记录](FLY.md#请求记录页)和[认证方式](../../plugins/docs/AUTH.md)。

### 验证

1. 启动服务并自动迁移。

```bash run
cargo run
```

2. 另开终端，进入同一目录。新建租户 `acme`，创建账户 `alice` 并赋予 `admin` 角色。下例使用临时密码文件，测试后删除它和 `cookies.txt`。

```bash exec
printf '%s\n' 'newsroom-demo-password' > password.txt
```

```bash exec
cargo run -- fly tenant create acme "Acme News"
```

```bash exec
cargo run -- fly user create alice --display-name Alice < password.txt
```

```bash exec
cargo run -- fly member add acme alice --role admin
```

3. 在演示数据库上回滚文章表，检查迁移状态，再重新建表并添加数据。

```bash exec
cargo run -- migrate down --force
```

预期输出：

```text output
MIGRATION
m20261006_000001_create_articles
```

```bash exec
cargo run -- migrate status
```

预期输出（账户插件自带的审计表与可选账户脚手架表保持 `applied`，文章表变为 `pending`）：

```text output
MIGRATION                                               STATUS
m20261022_000001_kxed_audit_log                         applied
m20261211_000001_kxed_audit_log_created_at_id           applied
m20261211_000002_kxed_audit_log_actor_created_at_id     applied
m20261209_000001_account_tables_newsroom_account_users  applied
m20261006_000001_create_articles                        pending
```

```bash exec
cargo run -- migrate up
```

预期输出：

```text output
MIGRATION
m20261006_000001_create_articles
```

灌入演示文章数据：

```bash exec
cargo run -- db seed --force
```

预期输出：

```text output
SEEDER
DemoSeeder
```

4. 未登录的 curl 请求应返回 401。获取 CSRF 令牌并登录后，检查跳转地址与文章标题。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/t/acme/articles
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/login | grep -o '<input[^>]*name="csrf"[^>]*>' | sed -n 's/.*value="\([^"]*\)".*/\1/p' | head -n 1)
test -n "$CSRF"
curl --silent --output /dev/null --write-out '%{http_code} %header{location}\n' --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode username=alice --data-urlencode password=newsroom-demo-password http://127.0.0.1:8080/account/login
curl --silent --cookie cookies.txt http://127.0.0.1:8080/t/acme/articles | grep -o 'Ship the admin panel' | head -n 1
```

预期输出：

```text output
401
303 /t/acme/articles
Ship the admin panel
```

浏览器打开 `http://127.0.0.1:8080/t/acme/articles`，以 `alice` 和 `newsroom-demo-password` 登录。页面应返回文章列表。账户只属于 `acme`，顶栏不会出现租户切换菜单。访问未加入的租户，不能看到任何文章。

### 跨应用统一登录态（SSO）

默认按应用隔离登录态。启用 SSO 时，在各应用的 `config/fly.toml` 中配置 `[accounts.sso]`，或调用 `FlyAccountPlugin::with_sso`、`FlyDatabaseAccountPlugin::with_sso`。

通过密钥管理系统向各应用注入同一个 `shared_key`（别名 `cookie_key`），采用标准 Base64 编码，解码后至少 64 字节。各应用可保留自己的 `app.key`。

下例用于无状态子站。总台省略 `login_url`。

```toml
[accounts.sso]
enabled = true
stateless = true
cookie_name = "kxed_sso"
cookie_domain = "example.com"
login_url = "https://hub.example.com/account/login"
allowed_redirect_hosts = ["hub.example.com", "miniapp.example.com"]
```

| 会话存储 | 配置 | 适用条件 |
| --- | --- | --- |
| 加密 Cookie | `stateless = true`，可用 `with_revocation_check` 自定义吊销检查 | 子站独立存储业务数据，验签后构建 `Viewer` 与 `ViewerProfile` |
| Redis 或 Valkey | 启用 `auth-redis`，用 `.with_redis_sessions()` 或 `auth.backend = "redis"`，会话后端选 `redis` 或 `cookie` | 各应用共用会话池和 `session_namespace`，可集中撤销 |
| SQL | 关闭无状态模式且未启用共享 Redis | 所有应用须共用 SeaORM 数据库。启动时有 `WARN` 提醒 |

#### 配置回跳和表单提交

- 单域反代省略 `cookie_domain`。仅在可信子域间共享 Cookie。`next` 只接受站内路径或 `allowed_redirect_hosts` 允许的 HTTP、HTTPS 地址，非法值返回 400。
- 白名单可写精确主机、IPv6 或 `*.example.com`。仅 `KXED_ENV=local` 允许 CIDR 和 `private`（localhost、回环、RFC 1918 与 `100.64.0.0/10`），其他环境预检和启动都会拒绝。
- 多入口可用 `{scheme}://{host}:18000/account/login`。子站按当前请求展开 `login_url`，跳转和 CSP 的 `form-action` 共用校验结果。未获允许的 Host 不会加入 CSP。
- `LivecellPlugin::with_hosts` 限定后台主机时，SSO 只作用在这些主机上：`form-action` 追加、`/account/*` 路由、登录跳转与账户 Cookie 都不出现在其他主机。C 端与机器主机保留应用自己的 CSP，`/account/login` 交给应用路由，未注册时返回 404，未登录的页面导航返回 401，不跳到总台。未调用 `with_hosts` 时全部主机都按后台处理。
- 仅限当前主机的 Cookie 无法跨域。若 `next` 指向其他主机，总台用当前主机替换目标主机，保留端口和路径。再次校验失败时记录 `WARN` 并回到总台默认页。
- 表单 POST 登录或两步验证完成后，同源回跳继续返回 303，跨端口或跨子域回跳返回 200 同源过渡页（`<meta http-equiv="refresh" content="0;url=...">` 并提供「立即跳转」按钮，无 JS 亦可完成跳转），复用登录页 `AccountPage` 卡片外观、宿主品牌与亮暗主题；文案通过 `fly-account-redirect-title`、`fly-account-redirect-heading`、`fly-account-redirect-detail`、`fly-account-redirect-progress` 与 `fly-account-redirect-action` 走 `Words` 多语言目录。

#### 在侧栏显示其他应用

`login_url` 指向登录页。若使用授权同步，通过 `AuthPlugin::with_sync_manifest` 提交的 `AppAuthzManifest.admin_url` 可登记应用后台地址。要在侧栏展示入口，还需要向 `FlyAccounts` 提供应用清单。

启用 `mesh` 时，由总台将入口组装成 `SwitcherAppEntry`，用 `FlySwitcherHub::publish_entries` 并发扇出到各在线子站的全部健康副本（返回 `SwitcherPublishReport`），子站用 `FlySwitcherSpoke` 同步。生产环境填完整 HTTPS 地址。按[切换器与工作台](FLY.md#侧栏多应用切换器)核对清单、应用权限和面板权限。

#### 区分租户成员角色与应用岗位

总台在登录、通过两步验证或切换租户后签发加密 Cookie。子站可用角色写审计或选择业务分支，授权仍交给 `Authorizer`。

| 要读的内容 | 读取方法 |
| --- | --- |
| 无状态子站的租户成员角色 | `Viewer::roles()` 读取总台 `AccountService` 签发的角色，最多一个，例如 `owner` 或 `admin`，也可能是空列表。页面、POST、上传、导出与 `RequestViewer` 取值一致 |
| 有状态会话的成员角色 | `roles()` 返回 `None` 表示凭据未携带角色。按 `subject` 与 `tenant` 查询成员关系，不能据此判定用户没有角色 |
| 授权同步下发的应用岗位 | `AppRole::"<app>:<key>"` 不在 Cookie 里。用 `ctx.require_state::<Arc<CedarAuthorizer>>()?` 取引擎，调用 `store().load_closure(&[principal], now_us).await?` 读取主体及未过期的父实体，按 `AppRole` 类型筛选 |

#### 验证子站退出与总台失联

总台和子站都注册 `MeshPlugin`，并让 `[accounts.sso.revocation]` 的 `mode` 保持 `auto` 或设为 `mesh`。`off` 会禁用远程核对。显式设为 `mesh` 而缺少插件时，启动失败。

| 操作或故障 | 预期结果 |
| --- | --- |
| 从无状态子站退出 | 子站通过 `kxed.sso.end_session` 将票据交给总台。总台验签后仅撤销对应会话，并经 Mesh `broadcast` 向其他子站的全部健康副本推送吊销事件。其他设备的会话不受影响 |
| 未接 Mesh、总台失联或票据缺少会话 ID | 子站清除本地会话和 SSO Cookie，停在提示页并提供总台链接。总台会话可能仍有效，直接访问登录页可能再次自动登录 |
| 单点登录后在子站签发密钥 | 只有带会话 ID 的已验证票据支持[一次性展示密钥](FLY.md#一次性展示密钥)。旧票据缺少编号时，先回总台重新登录 |
| 吊销检查无结论，`on_hub_unavailable = "fail_closed"`（默认） | 需要登录的页面和账户页返回 503 `authentication_unavailable`，保留 SSO Cookie，不跳转登录页 |
| 票据伪造、过期或已吊销 | 需要登录时跳转总台登录页 |

### 侧栏多应用切换器与运维管理页

用 `Panel::with_apps` 添加应用切换菜单。下例还注册设置、功能开关和审计页。设置和功能开关需要在主包的 `livecell-fly` 特性之外启用 `settings` 并注册 `SettingsPlugin`。可对照[运维面板入口](../../../examples/fly-tenant/src/ops.rs)取得 `AppCtx`、账户和运行时。

<!-- 不编译：应用需声明 Billing 设置组，并在插件启动时提供 app、accounts 和 runtime -->
```rust,ignore
use kxed::plugins::livecell::fly::ops::AuditLogResource;
use kxed::plugins::livecell::fly::{AppLink, Panel};
use kxed::plugins::settings::{FeaturesPage, SettingsPage};

let settings = SettingsPage::<Billing>::new(app.clone());
let settings_gate = settings.clone();
let features = FeaturesPage::new(app);
let features_gate = features.clone();

Panel::new("ops", "/ops", accounts)
    .with_apps([
        AppLink::new("Orders", "https://orders.example.com/ops")
            .description("Order operations")
            .active(),
        AppLink::new("Billing", "https://billing.example.com/ops")
            .description("Invoices and payouts"),
    ])
    .authorized_page(
        "settings/billing",
        "Billing settings",
        move || settings.clone(),
        move |viewer| settings_gate.allows(viewer),
    )
    .authorized_page(
        "features",
        "Feature flags",
        move || features.clone(),
        move |viewer| features_gate.allows(viewer),
    )
    .resource(AuditLogResource::new())
    .register(&runtime)?;
```

- 切换应用时浏览器执行整页跳转。
- 设置页和功能开关页分别按 `Settings::Action::"ManageSettings"` 和 `Features::Action::"ManageFeatures"` 请求授权。`authorized_page` 根据 `allows` 决定是否显示导航。打开页面和写入时会再次检查权限。两页都可以用 `with_action` 指定其他动作。
- 启用 `SettingsPlugin::with_audit_log()` 后，功能开关变更会记录当前操作者。[审计日志页](FLY.md#操作审计日志页)按 `Ops::Action::"ManageOps"` 请求授权，可按类型、对象、记录标识、操作者和日期筛选。

### 部署到反向代理之后

代理和后端同机时，直接读取连接地址会把访客都记为 `127.0.0.1`，导致多人共用登录限额。

让代理覆盖来源头并禁止外部直连后端。在部署环境的 `security` 配置中启用转发头。

```toml
[trusted_proxy]
policy = "forwarded_headers"
```

多层代理通过 `cidrs` 声明受信任的网段。核对[客户端 IP](../../../docs/guide/25-tls-grpc.md#客户端-ip)，确保登录限流、连接准入和业务请求使用正确来源。

默认推送使用 [SSE](LIVECELL.md#4-transport-合同)。让代理及时转发 `/_livecell/stream` 的响应，检查浏览器能收到 `: ping` 心跳和停机前的 `kxed.drain` 事件。

## 8. 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 本地 `http://127.0.0.1` 登录成功后又跳回登录页 | Session Cookie 默认开启 `Secure` 仅在 HTTPS 下发送 | 在本地开发环境配置 `config/environments/local/session.toml` 设 `cookie.secure = false` |
| 接入 `FlyAccountPlugin::seaorm` 后启动报插件冲突 | 同时手动注册了 `SessionPlugin` 或默认 guard 的 `AuthPlugin` | 删掉重复的 `SessionPlugin` 与 `AuthPlugin`（`FlyAccountPlugin::seaorm` 已自动配齐两者） |
| 创建用户后访问 `/t/acme/articles` 显示无权限 | 仅执行了 `fly user create`，尚未将该账号加入 `acme` 租户 | 运行 `cargo run -- fly member add acme <user> --role admin` 绑定租户角色 |
| 子站已登录，侧栏仍看不到应用切换器 | 当前用户可见的入口少于两个，或子站没收到清单 | 先核对总台 `snapshot()` 和子站 `pull_once` 的结果，再检查用户对各 `app:<slug>` 的访问权限 |
| 已经打开的记录被收回权限，操作被拒后仍显示旧内容 | 面板仍允许访问，内页动作单独被拒 | 在需要清空内容的资源注册后调用 `.clear_on_forbidden_event()`，按[失权场景](FLY.md#授权复核与超时收紧)复测 |
| 自定义 CSS 换了 `--kxed-primary` 但输入框焦点框还是蓝色 | 焦点环 `--kxed-ring` 在根节点已完成求值 | 在 `.kxed-fly` 规则块内一并声明 `--kxed-ring: var(--kxed-primary);` |

## 下一步

[账户运维](FLY.md#账户运维命令) · [页面设计](FLY-DESIGN.md) · [组件测试](LIVECELL.md#组件测试驱动) · [多租户示例](../../../examples/fly-tenant/README.md) · [多实例部署](../../../deploy/README.md#livecell-多进程)
