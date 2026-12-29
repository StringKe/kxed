# 用 Fly 搭建文章后台

[Livecell](../README.md) · [店铺后台示例](../../../examples/full-admin/README.md)

本篇先在本机运行内存版 `newsroom`。[数据库版](FLY-GUIDE-DATABASE.md)接着把存储换成 SQLite，验证租户登录。

| 阶段 | 从这里开始 | 完成时能看到什么 |
| --- | --- | --- |
| 内存版，本篇第 1 到 4 节 | [建工程](#1-工程骨架)、[写页面](#3-文章首页与入口)、[检查结果](#4-跑起来) | 首页显示 3 篇文章，其中 1 篇已发布。重启会还原数据 |
| 数据库版，第 7、8 节 | [配置和迁移](FLY-GUIDE-DATABASE.md#7-登录账户与租户)、[验证登录](FLY-GUIDE-DATABASE.md#验证)、[常见排错](FLY-GUIDE-DATABASE.md#8-常见排错) | `alice` 登录后只能访问自己所属租户的文章 |
| 可选功能，含第 5、6 节 | [扩展后台](FLY-GUIDE-EXTEND.md)、[单点登录与应用切换](../../../docs/how-to/FLY-SSO.md) | 按项目需要接入 |

准备好 [Rust 工具链](../../../README.md#快速开始)，并空出本机 8080 端口。示例使用 `kxed` 主包。[独立包的导入路径](../README.md#分层与-feature)另列。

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

`update(viewer, id, data)` 收到的 `data` 只包含本次允许提交的字段。隐藏（`.visible(false)`）、只读（`.readonly()`）、禁用（`.disabled()`）、没填新值的敏感或密码字段，以及当前编辑表单里没有声明的字段都会省略。

如果存储层按整条记录或整个嵌套对象落库，例如整列写回一个 JSON 对象，直接用 `data` 覆盖会清掉被省略的旧值。应在服务端先读出原记录，需要时一起核对乐观锁版本，再把 `data` 里允许修改的键合并进去。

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

## 下一步

接着做[数据库版](FLY-GUIDE-DATABASE.md)。它沿用本篇的 `src/articles.rs`、`src/home.rs` 和 `assets/app.css`。只想补页面能力时看[扩展后台](FLY-GUIDE-EXTEND.md)。
