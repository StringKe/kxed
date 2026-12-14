# 后台教程

本教程从零搭建一套叫 `newsroom` 的文章管理后台：前半部分在内存里跑通仪表盘首页、文章增删改查四个页面和侧栏导航，第 7 节再切换成 SQLite 数据库，接上账号登录、多租户隔离与角色权限（完整规范见 [Fly 合同](FLY.md)，线上同架构成品可访问 `https://admin.kxed.dev` 体验 [full-admin 示例](../../../examples/full-admin/README.md)，账号 `demo`，密码见 [示例说明页](https://kxed.dev/examples/full-admin)）。

- 术语与自动化门禁：组件名词见 [Livecell、SDUI 与 Fly 术语表](../../../docs/GLOSSARY.md#livecellsdui-与-fly)；仓库门禁 `cargo xtask guide-check` 会按本文代码块自动拼出工程并运行验证（见 [CONTRIBUTING](../../../CONTRIBUTING.md)）。

```mermaid
flowchart LR
    auth["FlyAccountPlugin<br/>登录 · TOTP · 租户成员角色"] --> panel["Panel 后台面板<br/>侧栏导航 · 明暗主题 · 布局"]
    panel --> dash["DashboardContract<br/>并发加载 Stat / Chart 卡片"]
    panel --> res["ResourceContract<br/>自动生成 List · Create · View · Edit 四页"]
```

本文统一从 `kxed` 根包导入；如果你在独立子 crate 中直接引用底层包，按下表对照路径（`sdui::` 已重导出全部运行时类型）：

| `kxed` 统一路径 | 独立 crate 路径 | 提供什么 |
|---|---|---|
| `kxed::plugins::livecell::` | `kxed_livecell::` | 底层组件引擎：`LiveComponent`、`Html`、`style!`、`Layout` |
| `kxed::plugins::livecell::sdui::` | `kxed_livecell::sdui::` | 界面组件：表单 `Schema`、输入框、表格、`StatWidget` |
| `kxed::plugins::livecell::fly::` | `kxed_livecell::fly::` | 后台框架：`Panel`、`ResourceContract`、增删改查页面 |
| `kxed::plugins::livecell::LivecellPlugin` | `kxed_plugins::livecell::LivecellPlugin` | 挂载到 `App` 的路由与生命周期插件 |

## 1. 工程骨架

先建一个空目录 `newsroom`，前半部分总共只有 6 个文件：

- `Cargo.toml`：引入 `livecell-fly` 特性（会自动带上组件库与会话支持，不用单写 `tokio` 或 `serde_json`，见 [README 快速开始](../../../README.md#快速开始)）。
- `assets/app.css`：后台主题色样式表（编译期通过 `style!(file: ...)` 内嵌进二进制，编译前必须先建好该文件）。
- `src/store.rs`：文章的增删改查数据层。
- `src/articles.rs`：文章列表、表单与权限定义。
- `src/home.rs`：首页统计卡片仪表盘。
- `src/main.rs`：组装侧栏面板并启动服务。

`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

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

这一步新建 `assets/app.css`，把后台默认蓝色主色换成青色（teal），明暗主题都会自动适配。注意换主色时要把悬停色和焦点外框 `--kxed-ring` 一起写在 `.kxed-fly` 里覆盖掉根节点的默认值（全部颜色变量见 [Livecell 主题 token](LIVECELL.md#主题-token)）。

## 3. 文章、首页与入口

### 第 1 步：数据存取层 `src/store.rs`

我们先用内存数组预置 3 篇示例文章，所有读写方法都显式接收 `tenant` 参数（前半部分固定返回 `"public"`，第 7 节换 SQLite 时 `articles.rs` 不用改一行代码）。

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

在 Fly 里，实现一个 `ResourceContract` 就能一次生成列表、新建、详情和编辑四个页面。你只需要写清表格有哪些列（`table`）、表单有哪些输入框（`form`）、当前用户能做什么操作（`access`）以及增删改查调哪个函数。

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

- 详情标题与分页器：`record_label` 返回文章标题作为详情页和编辑页的顶栏标题（多语言接入见 [4. 跑起来](#4-跑起来)）；小表用 `MemoryRecords` 在内存搜索分页，大表换用 `SeaOrmStore::list` 让数据库执行分页（见 [Fly 合同](FLY.md)）。
- 复用后端 `Policy`：如果你的 JSON API 已经写了对象级 `Policy`，在后台可以通过 `LivecellPlugin::app_ctx()` 直接调 `record_access` 共用同一套权限规则：

<!-- 不编译：find 是业务 service 的取数方法，Post 需要用 App::policy 登记 Policy -->
```rust,ignore
async fn access(&self, viewer: &Viewer, id: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
    let Some(id) = id else {
        return Ok(ResourceAccess::none().allow(ResourceOperation::List).allow(ResourceOperation::Create));
    };
    let post = self.find(viewer, id).await?;
    self.app.record_access(viewer, &post).await
}
```

### 第 3 步：仪表盘首页 `src/home.rs`

首页实现 `DashboardContract`，里面的每张统计卡片是一个独立的 `DashboardWidget`，打开页面时先出骨架屏，再后台并发拉数填入。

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

单张卡片拉数失败不会拖垮整张首页（详见 [Fly 的仪表盘](FLY.md#仪表盘) 与 [fly-tenant 示例](../../../examples/fly-tenant/README.md)）：

| `load` 返回值 | 卡片在页面上的显示效果 |
| --- | --- |
| `Ok(WidgetData::new(data))` | 正常显示统计数字（查出 0 就显示 0），右上角按浏览器时区显示更新时间 |
| `Ok(WidgetData::empty())` | 显示「暂无数据」，适合尚未产生统计项的新租户 |
| `Err`（`Denied` 或 `NotFound`） | 显示无权限或不存在提示，不显示数字，也不出重试按钮 |
| `Err`（`Failed` / `Unconfirmed`）或超 5 秒（`WIDGET_LOAD_TIMEOUT`） | 显示加载失败或超时，带单卡 `Retry` 按钮；手动刷新失败时保留上次旧读数并标过期 |
| `Err`（`Invalid` 或 `Conflict`） | 撤下旧读数，显示具体业务错误文案与 `Retry` 按钮 |

### 第 4 步：组装入口 `src/main.rs`

用 `Panel::new` 把品牌名、首页仪表盘和文章资源挂到根路径 `"/"`，默认监听 `127.0.0.1:8080`（见 [进程缺省行为](../../../docs/CONFIGURATION.md#进程缺省行为)）。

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

启动服务：

```bash run
cargo run
```

另开一个终端，测试首页、文章列表和不存在的文章 ID：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/articles
curl --silent http://127.0.0.1:8080/articles | grep -o 'Ship the admin panel' | head -n 1
curl --silent http://127.0.0.1:8080/articles/999 | grep -o 'Back to Articles' | head -n 1
```

预期输出（Livecell 首屏壳恒返回 200，找不到记录时渲染带返回按钮的 404 结果卡片）：

```text output
200
200
Ship the admin panel
Back to Articles
```

现在用浏览器打开 `http://127.0.0.1:8080/`，你会看到完整的管理后台：

- 首页与侧栏：左侧导航固定显示 `Dashboard` 和 `Articles`，右上角可切换明暗主题；首页卡片显示 `All articles` 为 3、`Published` 为 1，点 `Refresh` 局部刷新读数。
- 列表搜索与排序：点进 `Articles` 后输入关键词或点表头排序，条件实时同步到浏览器地址栏 URL，刷新页面或点后退都不会丢筛选状态。
- 新建、编辑与删除：点 `New Article` 新建文章（标题少于 3 个字会在本地和服务端同时报错拦截），点表格行进入编辑页，点删除弹出二次确认框。

### 把界面切换成中文或多语言

Fly 内置了英文（`en`）、简体中文（`zh-CN`）和印地语（`hi`）三套系统界面文案（详见 [页面之外的界面语言](LIVECELL.md#页面之外的界面语言) 与 [Fly 界面语言](FLY.md#界面语言)）：

- 启用内置中文：在 `config/i18n.toml` 里写 `supported = ["en", "zh-CN"]`（可加 `default_locale = "zh-CN"`），按钮、分页、登录页会自动切换成中文。
- 翻译你自己的列名和表单标签：把业务 `.ftl` 翻译文件编成 `static MESSAGES: LazyLock<Builtin>`，传给 `LivecellPlugin::new().with_messages(&MESSAGES)?`（普通 HTTP API 也要用时再注册 `I18nPlugin` 指向同一批文件，见 [fly-tenant](../../../examples/fly-tenant/README.md)）：

| 业务文案所在位置 | 调用方法 |
| --- | --- |
| 表格列名、表单字段 label、输入提示、品牌名 | `MESSAGES.label(key)` |
| 页面标题 `heading`、提交按钮、角色名、成功提示条 | `Text::msg(key)` |
| 数据层返回的业务报错 | `ResourceError::translated(kind, MESSAGES.message(key))` |
| `localized_label`、`localized_plural_label`、`record_label` | `MESSAGES.text(page, key)` |
| 自定义组件生命周期内取字符串 | `MESSAGES.text(&ctx, key)`（`render` 内可用 `ctx.t(key)`） |
| 普通 HTTP 接口 / 后台任务无请求入口 | 接口加 `language: RequestLanguage` 调 `MESSAGES.text(&language, key)`；后台任务调 `MESSAGES.text(&ctx.livecell()?.language(locale), key)` |

## 5. 四个页面各自要什么

`Panel::resource` 默认把 `plural_label()` 转成小写路径，自动挂好四个标准页面（在线演示见 [`ListPage`](https://admin.kxed.dev/admin/products)、[`CreatePage`](https://admin.kxed.dev/admin/products/create)、[`ViewPage`](https://admin.kxed.dev/admin/products/1)、[`EditPage`](https://admin.kxed.dev/admin/products/1/edit)）：

| 页面 | 自动生成的路由 | 页面内部调用的 `ResourceContract` 方法 |
|---|---|---|
| `ListPage` | `/articles` | `access`（表级 `None` + 每行 `Some(id)`）、`table`、`table_defaults`、`tree_parent`、`list`/`records`、`key_field`、`delete`、自定义动作；开启回收站另调 `list_deleted` 与 `restore` |
| `CreatePage` | `/articles/create` | `access`（`None`）、`form`、`blank_form`、`mount_form`、`validator`、`dehydrator`、`create`、自定义动作 |
| `ViewPage` | `/articles/{id}` | `access`（`Some(id)`）、`find`、`record_value`、`infolist`、`record_label`、`delete`、自定义动作 |
| `EditPage` | `/articles/{id}/edit` | `access`（`Some(id)`）、`find`、`record_value`、`mount_form`、`form`、`validator`、`dehydrator`、`update`、`delete`、`record_label`、自定义动作 |

写一个新的 `ResourceContract` 时，必填项只有 `Record`、`Id`、`label`、`form`、`access`、`find` 和 `list`（或 `records`），其余方法都有开箱即用的默认实现：

| 可选覆写的方法 | 不写时的默认行为 |
| --- | --- |
| `plural_label` / `routes` | 复数名同 `label`，按它生成四条路由 |
| `key_field` / `record_id` / `version_field` | 主键列默认 `"id"`，按 `FromStr` 解析，默认不开乐观锁 |
| `table` / `infolist` / `record_value` | 从表单提取顶层非敏感字段生成表格列与只读详情（自动隐藏 `tenant` 等内部列） |
| `validator` / `dehydrator` | 自动按 `form()` 上的字段规则做校验，并过滤掉只读、禁用、隐藏和未声明字段 |
| `create` / `update` / `delete` / `actions` | 只读资源不用写增删改（默认返回 `Failed`）；自定义动作默认为空 |

常用业务扩展点速查：

- 防多人同时改同一行互相覆盖（乐观锁）：实体加 `#[lock_version]` 后覆写 `version_field()`，在 `update` 里调 `update_checked` 转成 `ResourceError::version_conflict()`（见 [乐观锁](../../plugins/docs/SEAORM.md#乐观锁) 与 [Fly 乐观锁](FLY.md#乐观锁)）。
- 行操作按钮与批量事务：自定义审批或上下架按钮写进 `actions()` 并实现 `authorize_action`（或用 `ResourceAction::run(proc)` 绑 procedure，见 [FLY 自定义动作](FLY.md#自定义动作)）；批量事务用 `store.bulk(viewer, ids).transactional()`（见 [批量写入](FLY.md#批量写入)）。
- CSV 导入导出与回收站：把内置 `ExportAction` / `ImportAction` 放进 `actions()` 即得 CSV 导入导出（见 [导出与导入](FLY.md#导出与导入)）；软删除回收站实现 `list_deleted` / `restore` 并放行 `ResourceOperation::Restore`（见 [回收站](FLY.md#回收站)）。
- 菜单分组与顶栏布局：用 `.group("Content", ..)` 给侧栏加折叠分组，用 `.layout(..)` 切换侧栏（默认 `Layout::side()`）、混合栏（`Layout::mix()`）、纯顶栏（`Layout::top()`）和多标签页栏（`.tabs_bar()`，见 [Panel 与导航](FLY-DESIGN.md#panel-与导航)）：

<!-- 不编译：Panel 链的片段，Articles 与 Tags 是应用自己的 Resource -->
```rust,ignore
use kxed::plugins::livecell::fly::{Layout, Panel};

Panel::new("newsroom", "/", access)
    .dashboard("/", Home::default)
    .group("Content", |panel| panel.resource(articles).resource(tags))
    .layout(Layout::mix().tabs_bar())
```

- 在自定义 API 里复用表单校验规则：字段显隐联动（[visible_when](SDUI.md#本地联动-visible_when)）和基础规则（[客户端校验](SDUI.md#客户端校验)）前后端共用，唯一键冲突可在数据层返回 `ResourceError::conflict(msg).on_field(name)` 标红对应输入框。表单外的接口也能直接调用同一套 `Validator`：

```rust
ResourceError::validate(&Validator::from_schema(Self::form()), data, viewer)?;
```

如果该入口拿到了请求语言参数，改调本地化版本返回对应语言的报错文案：

```rust
ResourceError::validate_localized(&Validator::from_schema(Self::form()), data, viewer, &language)?;
```

## 6. 生命周期与部署

把 Fly 后台部署到线上或多节点集群前，注意四条运行边界：

- 渲染函数不查库：`render` 是纯同步拼接 HTML，查数据库和调外部接口一律放在 `mount`、`event`、`info`、`query` 里执行，且每次查询都要带上 `Viewer` 的租户条件（开启审计列的实体在 `SeaOrmStore` 需打开审计以走软删除，见 [审计与软删除](FLY.md#审计与软删除)）。
- 区分首次打开与断线重连：只有 `MountReason::Initial` 代表用户新打开页面（`Navigate` 是页内跳转，`Remount` 是跨节点重连恢复），一次性写操作只放在 `Initial` 分支或加幂等键保护。
- 多实例文件上传与静态资源：多实例部署时，`UploadHandler` 必须存到对象存储（如 `ObjectStoreUploads`）或共享磁盘，并给文件字段配 `verify_token`（见 [租户权限与数据条件](FLY.md#租户权限与数据条件) 与 [livecell-cluster](../../../examples/livecell-cluster/README.md)）；各实例的 `livecell.assets.local_dir` 静态文件也要保持一致（见 [Livecell 多实例部署](../../../deploy/README.md#livecell-多进程)）。

### 服务端事件驱动页面自动刷新

后台订单被别的接口发货后，想让正在看页面的运营人员不用点刷新就看到新状态：让自定义页面在 `mount` 里调 `ctx.subscribe(format!("orders:{tenant}"))`，并在后端事件订阅函数里往该频道发一条通知（`publish` 会自动通知全集群所有在线节点，见 [LIVECELL 第 10 节](LIVECELL.md#10-通知和-realtime)）：

```rust
#[on(OrderShipped)]
async fn refresh_orders(ctx: &AppCtx, event: OrderShipped) -> Result<(), AppErr> {
    let topic = format!("orders:{}", event.tenant);
    if let Err(error) = ctx.livecell()?.publish(&topic, "order.shipped", &event).await {
        kxed::tracing::warn!(%error, %topic, "order pages were not refreshed");
    }
    Ok(())
}
```

## 7. 登录、账户与租户

现在把演示版升级成带真实登录、SQLite 存储和多租户隔离的后台：所有面板路径挂到 `/t/{tenant}` 下，未登录访问自动跳转到 `/account/login`。这一步由三个内置部件配合完成：

| 内置部件 | 作用 |
|---|---|
| `SeaOrmAccountService` | 管理用户表、密码哈希、防爆破限流、两步验证（TOTP）和租户成员关系 |
| `FlyAccounts` | 在每次请求与点击动作时实时查表核对用户的租户成员角色 |
| `FlyAccountPlugin::seaorm` | 一键挂载登录、退出、改密、TOTP 绑定、租户切换页面和数据库 session 存储 |

### 依赖与配置

第 1 步：把依赖切换为 `livecell-fly-seaorm`、SQLite、迁移与 `security` 安全插件，`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-fly-seaorm", "seaorm-sqlite", "seaorm-migration", "security"] }
```

第 2 步：准备配置文件。本地开发专属项放进 `config/environments/local/`，这样线上设 `KXED_ENV=production` 时不会误关 HTTPS Cookie 或误信直连 IP（见 [打包自有应用](../../../deploy/README.md#打包自有应用) 与 [Fly 账户与会话](FLY.md#账户与会话)）。

本地直连开发设来源 IP 策略为 `peer`，新建 `config/environments/local/security.toml`：

```toml
[trusted_proxy]
policy = "peer"
```

本地 `http://127.0.0.1` 没有 TLS 证书，关闭开发环境的 Cookie `Secure` 限制，新建 `config/environments/local/session.toml`：

```toml
[cookie]
secure = false
```

指定 SQLite 数据库文件（服务进程与命令行工具在同一目录下共用该文件），新建 `config/database.toml`：

```toml
url = "sqlite://newsroom.sqlite?mode=rwc"
max_connections = 8
```

开启 SQLite WAL 模式避免服务运行期间跑运维命令撞锁，新建 `config/environments/local/database.toml`：

```toml
sqlite_journal_mode = "wal"
```

配置手机验证器扫码显示的签发方名称，新建 `config/fly.toml`：

```toml
[accounts]
totp_issuer = "newsroom"
```

填入本地开发用的固定加密密钥（线上请用 `KXED__APP__KEY` 注入新生成的随机密钥，见 [密钥生成](../../../deploy/README.md#密钥生成)），新建 `config/environments/local/app.toml`：

```toml
key = "ZmVkY2JhOTg3NjU0MzIxMGZlZGNiYTk4NzY1NDMyMTBmZWRjYmE5ODc2NTQzMjEwZmVkY2JhOTg3NjU0MzIxMA=="
```

- 调大上传限制提示：`security.max_body_bytes`、`server.http.max_body_bytes` 和 Livecell 上传限制默认都是 2 MiB，允许传大文件时记得三处一起调大。

### 表与迁移

迁移和账户插件使用同一份 `AccountTables`。把 `SeaOrmAccountService::migrations(account_tables())` 放在迁移列表最前面，后面接上文章表 `CreateArticles`，并写一个 `DemoSeeder` 供命令行灌入初始演示文章（`FlyAccountPlugin::seaorm` 会在启动时自动建好认证和 session 表，不用手写迁移；详见 [业务表迁移](../../plugins/docs/SEAORM.md#业务表迁移) 与 [迁移与演示数据](../../../docs/guide/06-migrations.md#演示数据)）。

新建 `src/db.rs`：

```rust
use crate::store::entity as article;
use kxed::plugins::livecell::fly::seaorm::{AccountTables, SeaOrmAccountService};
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
        let mut migrations = SeaOrmAccountService::migrations(account_tables());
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

把 `src/store.rs` 换成 SeaORM 数据库实现，对外方法名和参数保持原样（`articles.rs` 完全不用动）。每次调用 `tenant` 都会经 `member_role_of` 实时查库确认该用户仍在当前租户内，被踢出租户的人点任何按钮都会立刻被拦下；所有 SQL 都带 `Column::TenantId.eq(tenant)` 隔离数据（数据库报错自动转为 `ResourceError`，见 [可选 SeaORM 数据服务](FLY.md#可选-seaorm-数据服务)）。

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

### 接线

更新 `src/main.rs`。用 `FlyAccountPlugin::seaorm` 注册账户路由和数据库会话，避免重复注册 `SessionPlugin` 或 `AuthPlugin`。显式启用 `Tenancy::Multi`，再在 `with_panels` 回调里把面板挂到 `/t/{tenant}` 下。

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
        .plugin(accounts)
        .run()
        .await
}
```

### 可选的成员、用户和租户管理页

应用通过 `Authorizer` 决定谁能管理成员、用户和租户。下面沿用 [fly-tenant 的角色与授权器](../../../examples/fly-tenant/src/roles.rs)。业务租户的 `admin` 可以管理本租户成员。运维租户 `ops` 的 `operator` 可以管理全站用户和租户。完整接法见 [main.rs](../../../examples/fly-tenant/src/main.rs)。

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

`with_role_labels` 只设置本应用顶栏账户菜单的角色显示名。未配置的角色显示原值。`with_role_options` 限制成员页可填写的角色。两项配置都不授予权限。显示名使用 `Text::msg` 时，把相应的文案加入应用语言目录。详见[内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)。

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

- 开放自助注册：在 `FlyAccountPlugin` 链上加 `.with_registration()` 即开启 `/account/register` 页面（见 [自助注册](FLY.md#自助注册)）；自定义 JSON 注册接口把路径加入 `auth.anonymous_paths` 后调用 `register` 即可（成功建立登录 session，重名返 409 `username_taken`，密码过短返 422 `password_too_short`）：

<!-- 不编译：handler 主体片段，可编译完整版见 examples/fly-tenant/src/signup.rs -->
```rust,ignore
let accounts = ctx.fly_accounts()?;
let id = accounts.register(&session, ctx.client_ip(), &signup.username, &signup.password).await?;
```

- [模拟登录](FLY.md#模拟登录)由应用授权器按 `Auth::Action::"Impersonate"` 检查操作者和目标账户。运维页面的接法见[队列页与死信页](FLY.md#队列页与死信页)和[请求记录页](FLY.md#请求记录页)。
- 移动端 JWT 并存与上线预检：后台与移动端 API 共存时加 `.guard(AuthGuard::new("api")?)` 并设 `auth.jwt.guard = "api"`（见 [认证合同](../../plugins/docs/AUTH.md)）；上线前跑 `config check` 可离线核对全部配置（见 [不在预检范围的项](../../../docs/CONFIGURATION.md#不在预检范围的项)）。

### 验证

第 1 步：启动服务，自动完成数据库建表与迁移：

```bash run
cargo run
```

第 2 步：另开一个终端，用内置的 `fly` 命令创建租户 `acme`，并给成员 `alice` 指定 `admin` 角色（手工在终端跑 `fly user create` 会提示无回显输入密码，这里用临时文件重定向演示，用完删掉 `password.txt`）：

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

- 日常账号维护命令：重置密码用 `fly user password alice`（旧登录态立刻作废），重置两步验证用 `fly totp reset`，停用账号用 `fly user disable`，换了新 `app.key` 后跑 `fly totp rekey` 重加密密钥（完整参数见 [账户运维命令](FLY.md#账户运维命令)）。

第 3 步：验证文章表回滚、查看迁移状态、重新建表并灌入 3 篇演示文章：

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

预期输出（可选账户脚手架表保持 `applied`，文章表变为 `pending`）：

```text output
MIGRATION                                               STATUS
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

第 4 步：验证未登录访问返回 401，带上 CSRF 令牌登录成功后 303 跳转到 `/t/acme/articles` 并读出文章标题：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/t/acme/articles
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/login | sed -n 's/.*name="csrf" type="hidden" value="\([^"]*\)".*/\1/p')
curl --silent --output /dev/null --write-out '%{http_code} %header{location}\n' --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode username=alice --data-urlencode password=newsroom-demo-password http://127.0.0.1:8080/account/login
curl --silent --cookie cookies.txt http://127.0.0.1:8080/t/acme/articles | grep -o 'Ship the admin panel' | head -n 1
```

预期输出：

```text output
401
303 /t/acme/articles
Ship the admin panel
```

现在用浏览器访问 `http://127.0.0.1:8080/t/acme/articles`，会自动跳到登录页；输入 `alice` 和 `newsroom-demo-password` 登录后回到文章列表。`alice` 只加入了 `acme`，顶栏显示个人账户菜单。加入多个租户后才显示租户切换菜单。扩容多实例时只需共用同一个数据库与 `app.key`，按 [多实例集群](../../../docs/guide/16-cluster.md) 配好组网方式，并把限流切到 Redis 或设 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=rate_limit`（见 [fly-tenant](../../../examples/fly-tenant/README.md)）。

### 跨应用统一登录态（SSO）

总台与多个子站（miniapp）各自拥有不同的 `app.slug` 或 `app.key` 时，默认会按应用前缀隔离会话 Cookie 与存储命名空间。

需要在多应用间无感漫游登录态时，可在代码侧通过 `FlyAccountPlugin::with_sso` / `FlyDatabaseAccountPlugin::with_sso` 启用，或在部署环境的 `fly` 配置文件中写入：

```toml
[fly.accounts.sso]
enabled = true
stateless = true                  # 方案 A：无状态自包含 AEAD Cookie SSO，子应用无需共享 Hub 数据库
cookie_name = "kxed_sso"          # 覆盖各自 app.slug 前缀
cookie_domain = ".example.com"    # 同根域共享；同域反代下留空走 host-only
session_namespace = "corp_sso"    # 方案 B：共享 Redis / Valkey 时统一命名空间与键前缀
login_url = "https://hub.example.com/account/login" # 子站未登录时 302 跳转总台并附带校验后的 next；多入口地址（localhost/局域网/Tailscale）可用 http://{host}:18000/account/login 或 {scheme}://{host}:18000/account/login
allowed_redirect_hosts = ["hub.example.com", "miniapp.example.com"]
shared_key = "base64:..."         # AEAD 加密共享密钥（标准 Base64，>= 64 字节，与 app.key 同格式，别名 cookie_key），与各应用 app.key 解耦
```

多应用使用 `FlyAccountPlugin::seaorm` 时，为避免被迫共用同一个业务数据库，提供两种免同库一等方案：

- **方案 A：无状态自包含 AEAD 签名 Cookie（零共享库、零额外中间件）**：在总台与子站开启 `FlySsoConfig::enabled().with_stateless(true).with_cookie_key(key)`（或 TOML `stateless = true` + `shared_key` / `cookie_key`）。总台登录、两步验证与切租户时自动签发 AEAD 加密 Cookie（携带 `user_id`/`email`/`name`/`tenant`/`roles`/`issued_at`/`exp` 与可选 `version`）；子站连接各自独立 SeaORM 业务库即可直接验签构建 `Viewer` 与 `ViewerProfile`，并完整支持 `login_url` 跨站回跳、跨子域登出清 Cookie 以及 `with_revocation_check` 撤销钩子。
- **方案 B：共享 Redis / Valkey 会话池（独立业务库 + 即时全网撤销）**：启用 `auth-redis` 后，在 `FlyAccountPlugin::seaorm(..)` 上链式调用 `.with_redis_sessions()`，或在配置中设置 `auth.backend = "redis"`（配合 `session.backend = "redis"` 或 `"cookie"`）。各应用业务表保持完全独立、仅共享同一 Redis/Valkey 会话池（自动复用 `sso.session_namespace` 对齐键前缀），总台撤销或踢下线后全网即时失效。
- **启动诊断**：若开启 `sso.enabled = true` 但既未启用 `stateless` 也未配置共享 Redis，启动日志会输出 `WARN` 提示当前仍要求共用同一 SeaORM 数据库，并给出上述两种免同库切换指引。
- **多 Host 同域登录与防死循环**：
  - Spoke `login_url` 与 `[mesh.iam].admin_url` 均支持 `{host}` 与可选 `{scheme}` 占位符（如 `http://{host}:18000/account/login`、`http://{host}:18100/admin`）。Spoke 重定向按请求 `Host`（域名、IPv4 或 IPv6 `[::1]`）经 `allowed_redirect_hosts` 校验后展开，Hub/Spoke 侧栏应用切换器同样按当前请求 `Host` 展开；
  - `KXED_ENV=local` 下 `allowed_redirect_hosts` 支持 `"private"`（`localhost`、`127.0.0.0/8`、`::1`、RFC 1918 与 Tailscale `100.64.0.0/10`）及显式 CIDR（如 `192.168.0.0/16`），非 `local` 环境在 `config check` 与启动期硬拦截报错；
  - Hub 侧在 `cookie_domain` 留空（host-only Cookie）且 `next` 指向异 Host 时，优先将 `next` 的 host 改写为当前 Hub 请求 host（保留原端口与路径）并复验 `allowed_redirect_hosts`，通过则跳往同 Host 目标应用，否则记 `WARN` 并安全降级回本 Hub 默认落点，杜绝跨 Host 无法携带 Cookie 导致的无限重定向。
- **子站退出连带结束总台会话**：子站与总台都启用 `MeshPlugin` 且吊销核对没关（`revocation.mode` 不是 `off`）时，子站退出会通过 Mesh 方法 `kxed.sso.end_session` 把 SSO 票据交给总台，总台验签后只撤销票据所属的那一条会话，并推送给其他子站。没接 Mesh、总台失联或票据不带会话 ID 时，子站照常清掉自己的会话和 SSO Cookie，但停在提示页，说明总台会话仍在，并给出前往总台的链接；这时直接回登录页会被总台静默签回。
- **写方法里读成员角色**：无状态子站的 `Viewer::roles()` 返回 SSO Cookie 里总台签发的当前租户成员角色（总台 `AccountService` 的租户成员角色，最多一个，如 `owner`、`admin`；页面、POST、上传、导出与 `RequestViewer` 拿到同一份），可以直接写进审计行或做业务分支；授权仍走 `Authorizer`。有状态会话的 `Viewer` 不带角色，`roles()` 返回 `None`，应用按 `subject` 与 `tenant` 自己查，不能把 `None` 当成没有角色。
- **读应用岗位**：总台经授权同步下发的应用岗位（如 `AppRole::"<app>:<key>"`）不在 Cookie 里，`roles()` 读不到。应用从 `ctx.require_state::<Arc<CedarAuthorizer>>()` 取授权引擎，用 `store().load_closure(&[principal], now_us)` 读出主体的父实体闭包，再按实体类型筛选。
- **总台失联回 503**：吊销核对按 `on_hub_unavailable = "fail_closed"` 拿不到结论时，要求登录的页面回 `503`（code `authentication_unavailable`），不清 SSO Cookie、不跳总台登录，避免总台认得会话又签回来形成重定向循环；伪造、过期或已吊销的票据仍跳总台登录。
- **表单提交目标**：`login_url` 带 `{host}` 或 `{scheme}` 时，子站页面 CSP 的 `form-action` 按当前请求展开出总台 origin 并放行，与跳转用同一份展开结果；不在 `allowed_redirect_hosts` 里的 Host 不放行。
- **防开放重定向**：子站跳转与总台登录回跳均只接受合法站内路径或命中 `allowed_redirect_hosts` 白名单（支持精确主机、IPv6 与 `*.example.com` 通配）的 `http`/`https` 地址，恶意外部 `next` 直接返回 `400 Bad Request`。
- 未开启 `sso.enabled`（默认 `false`）时行为与原有单应用完全一致。

### 侧栏多应用切换器与运维管理页

多后台配合 SSO 部署时，可在面板上通过 `Panel::with_apps` 挂载应用切换器，并将运行期设置页（`SettingsPage`）、功能开关页（`FeaturesPage`）与只读操作审计日志页（`AuditLogResource`）统一收入运维面板：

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

- **应用切换器**：侧栏顶部的跨应用链接一律走浏览器原生整页跳转，不经 Livecell 内部拦截；未配置 `with_apps` 时零 DOM 变化。
- 设置页和功能开关页分别按 `Settings::Action::"ManageSettings"` 和 `Features::Action::"ManageFeatures"` 请求授权。`authorized_page` 根据 `allows` 决定是否显示导航。打开页面和写入时会再次检查权限。两页都可以用 `with_action` 指定其他动作。
- 启用 `SettingsPlugin::with_audit_log()` 后，功能开关变更会记录当前操作者。[审计日志页](FLY.md#操作审计日志页)按 `Ops::Action::"ManageOps"` 请求授权，可按类型、对象与操作者筛选记录。

### 部署到反向代理之后

线上把 Caddy 或 NGINX 架在 `127.0.0.1:8080` 前面时，后端看到的 TCP 连接对端永远是 `127.0.0.1`。如果忘了改代理策略，全站访客都会算在同一个 IP 头上限流，一个人输错几次密码就会把所有人都锁在门外。

上线时设置环境变量 `KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers`，或者写入对应部署环境的 `security` 配置文件：

```toml
[trusted_proxy]
policy = "forwarded_headers"
```

- 单层与多层代理：只有一层反向代理且后端端口不对外直连时，默认取 `X-Forwarded-For` 最右侧 IP 即可；前面经过 CDN 加网关多层代理时，用 `cidrs` 列出受信任代理网段（见 [客户端 IP](../../../docs/guide/25-tls-grpc.md#客户端-ip)）。登录限流、Livecell 连接准入和业务 `ClientIp` 都共用这一处还原结果。

## 8. 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 本地 `http://127.0.0.1` 登录成功后又跳回登录页 | Session Cookie 默认开启 `Secure` 仅在 HTTPS 下发送 | 在本地开发环境配置 `config/environments/local/session.toml` 设 `cookie.secure = false` |
| 接入 `FlyAccountPlugin::seaorm` 后启动报插件冲突 | 同时手动注册了 `SessionPlugin` 或默认 guard 的 `AuthPlugin` | 删掉重复的 `SessionPlugin` 与 `AuthPlugin`（`FlyAccountPlugin::seaorm` 已自动配齐两者） |
| 创建用户后访问 `/t/acme/articles` 显示无权限 | 仅执行了 `fly user create`，尚未将该账号加入 `acme` 租户 | 运行 `cargo run -- fly member add acme <user> --role admin` 绑定租户角色 |
| 自定义 CSS 换了 `--kxed-primary` 但输入框焦点框还是蓝色 | 焦点环 `--kxed-ring` 在根节点已完成求值 | 在 `.kxed-fly` 规则块内一并声明 `--kxed-ring: var(--kxed-primary);` |

## 下一步

| 想加什么能力 | 看哪份文档 |
|---|---|
| 理解 Session、JWT 与可撤销 Token 的安全边界 | [`AUTH.md`](../../plugins/docs/AUTH.md) |
| 查阅 `ResourceContract`、`Panel` 与账户接口全部细节 | [`FLY.md`](FLY.md) |
| 做多卡片并发仪表盘首页 | [`FLY.md` 的仪表盘](FLY.md#仪表盘) |
| 在后台直接看任务积压、暂停队列和重放死信 | [`FLY.md` 的队列页与死信页](FLY.md#队列页与死信页) |
| 顶栏一键跨模块全局搜索（`Panel::with_global_search()`） | [`FLY.md` 的全局搜索](FLY.md#全局搜索) |
| 顶栏通知小铃铛与站内信抽屉 | [`FLY.md` 的通知中心](FLY.md#通知中心) |
| 了解多实例下页面状态固定与跨节点转发 | [`LIVECELL.md` 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| 查阅全部表单字段、表格列与弹窗组件 | [`SDUI.md`](SDUI.md) |
| 不启动浏览器直接用 `LiveTest` 写后台页面单测 | [`LIVECELL.md` 的组件测试驱动](LIVECELL.md#组件测试驱动) |
| 查阅自定义页面的排版、空状态与错误页设计规范 | [`FLY-DESIGN.md`](FLY-DESIGN.md) |
| 上线前核对多实例共享存储与反向代理配置清单 | [Livecell 多实例部署](../../../deploy/README.md#livecell-多进程) |
| 数据库迁移与测试种子数据管理 | [迁移与演示数据](../../../docs/guide/06-migrations.md) |
| 参考多租户、多角色完整可运行工程 | [fly-tenant 示例](../../../examples/fly-tenant/README.md) |
| 参考多节点文件上传与实时广播完整工程 | [livecell-cluster 示例](../../../examples/livecell-cluster/README.md) |
