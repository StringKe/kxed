# Fly CRUD 教程

本教程从空目录做出一个文章后台 `newsroom`：列表、新建、详情、编辑和侧栏导航，再接上登录、租户与 session。第 1 到第 6 节的数据放在进程内存里，第 7 节换成 SQLite，并加入账户、租户与 session 存储。它使用独立 Fly 应用层，字段与布局由 SDUI 提供。完整行为见 [Fly 合同](FLY.md)。

遇到不认识的名字（`MountReason`、`ViewState`、`DataScope`、`Builtin` 等）查 [术语表的 Livecell、SDUI 与 Fly](GLOSSARY.md#livecellsdui-与-fly)。

本节的导入路径写成 facade 形式，适用于依赖 `kxed` crate 的应用。直接依赖 Livecell 各独立 crate 时按下表替换，其余不变。

| facade 路径 | 直接依赖 crate 时的路径 | 内容 |
|---|---|---|
| `kxed::plugins::livecell::` | `kxed_livecell::` | runtime 层：`LiveComponent`、`Html`、`elements`、`style!`、`Layout` |
| `kxed::plugins::livecell::sdui::` | `kxed_livecell_sdui::` | 基础组件：`Schema`、字段、表格、`PanelLayout`、`ResourcePage` |
| `kxed::plugins::livecell::fly::` | `kxed_livecell_fly::` | 应用层：`Panel`、`ResourceContract`、CRUD 页面与路由 |
| `kxed::plugins::livecell::LivecellPlugin` | `kxed_plugin_livecell::LivecellPlugin` | host adapter：页面路由与 lifecycle |

schema 层整体 re-export 了 runtime 层，因此 `sdui::` 一条路径就能取到两层的全部公开类型。直接 crate 与 facade 路径指向相同类型。

门禁的 `cargo xtask guide-check` 按本文重建工程并编译，第 4 节与第 7 节的验证命令会真实运行，输出与本文的预期输出逐行比对，规则见 [CONTRIBUTING](../CONTRIBUTING.md)。

## 1. 工程骨架

```text
newsroom/
  Cargo.toml
  assets/
    app.css
  src/
    main.rs
    articles.rs
    home.rs
    store.rs
```

`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["livecell-fly"] }
```

依赖写法照抄 [README 快速开始](../README.md#快速开始)，edition 保留 `cargo new` 生成的 2024。本教程只用 SQLite，不需要补丁表；换成 PostgreSQL 或 MySQL 的 feature 时加上 [依赖补丁](../README.md#依赖补丁)的补丁表。

`livecell-fly` 隐含 `livecell-sdui`、`livecell`、`auth-session` 与 `session`，选入应用层、基础组件、runtime 与登录所需的 plugin。只使用基础组件时选 `livecell-sdui`，只写自有 HTML 时选 `livecell`。`serde_json` 与 `tokio` 由 facade re-export，不必写进依赖表。

`assets/app.css` 必须在编译前就存在：`style!(file: ...)` 展开成 `include_str!`，缺文件是编译错误而不是运行期 404。

## 2. assets/app.css

```css
/* 主色换成 Mantine 的 teal 色阶，档位与 color.css 的 .kxed-color-teal 相同：实心 teal-9，文字 --kxed-teal-text。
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

`tokens.css` 在 `:root` 由基础色派生出语义色。自定义属性里的 `var()` 在声明它的元素上求值后再继承，`--kxed-ring` 与 `--kxed-focus-outline` 在 `:root` 已经算成蓝色，只改 `--kxed-primary` 时 hover、light 底与焦点环仍是原来的蓝色，因此换主色要在同一作用域把上面这组变量连同焦点环一起重新声明。按钮的 `--kxed-role-*` 声明在 `.kxed-color-primary` 元素上，会读到这里的新值。色阶、阴影与圆角的取值见 [Livecell 主题 token](LIVECELL.md#主题-token)。

样式使用普通 CSS 文件与语义 class。不使用 Tailwind CSS、utility CSS framework 或 PostCSS。

## 3. 文章、首页与入口

代码分成四个文件：`store.rs` 存取文章，`articles.rs` 把文章声明成 Fly Resource，`home.rs` 是首页仪表盘，`main.rs` 组装 Panel 与 App。第 7 节换存储时只重写 `store.rs` 与 `main.rs`，Resource 不变。

`store.rs` 的每个方法都带租户参数。本节只有一个公开租户 `public`，第 7 节按登录用户的成员资格给出租户，每条查询与写入都按它过滤。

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

`ResourceContract` 是 Resource 的显式契约：表单、表格、权限和四个数据操作都由应用写出，框架不从模型推断；`access` 与数据操作直接写成 `async fn`。`access` 先确认 viewer 属于某个租户，带 id 时再确认这一行在该租户里；其余方法都只操作这个租户的数据。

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

`record_label(record, page)` 给详情页与编辑页页头的记录称呼。`page` 是页面的界面语言（`PageLanguage`，带着 mount 时按 cookie 与 `Accept-Language` 协商出的 locale 与应用目录）；单语言应用不用它，参数写成 `_page`，多语言时传给 `MESSAGES.text(page, key)`，写法见 [4. 跑起来](#4-跑起来) 末尾的界面语言说明。

`list` 取列表的一页，`MemoryRecords` 在内存里完成搜索、排序与分页，适合一个租户的数据量能整页读回的场景。数据量大时改在 `list` 里调用 SeaORM 数据服务 `SeaOrmStore::list`；要树形子行与展开行时改为实现 `records`，返回 `SeaOrmStore::records` 这类数据源，见 [Fly 合同](FLY.md)。

记录级的查看、编辑与删除可以直接复用应用为记录类型登记的 Policy：`self.app.record_access(viewer, &record).await` 按 Policy 的 `view`、`update`、`delete` 三个动作给出 `ResourceAccess`，`view` 为 `Decision::NotFound` 时返回 NotFound，匿名 viewer 得到 `ResourceAccess::none()`。`self.app` 是构造时交给 Resource 的 `LivecellPlugin::app_ctx()`。列表与新建没有记录，仍在 `id` 为 `None` 时由 `access` 自己给出。同一条规则因此只写在 Policy 里，JSON API 的 `ctx.authorize` 与 Fly 后台一起生效。

按记录复用 Policy 的 access 写法如下：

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

首页是仪表盘：`DashboardContract` 给页面名字、说明、刷新按钮与卡片清单，每块卡片实现 `DashboardWidget`。卡片在 `load` 里按可信 viewer 取出自己的读数类型 `Data`，`build` 收到 `Option<&Data>`，只在取数成功时是 `Some`，所以读取失败不会画成一排 0。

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

`Stat::number` 直接收 `u64` 计数。`load` 的结果按卡片落成下面几种状态，一块卡片出错时其余卡片照常显示：

| `load` 返回 | 卡片 |
| --- | --- |
| `Ok(WidgetData::new(data))` | 就绪，`build` 收到 `Some(&data)`；查询得到的 0 照常显示 0 |
| `Ok(WidgetData::empty())` | 「暂无数据」，`build` 收到 `None`，用于数据源还没有这项统计的情况 |
| `Err`，kind 为 `Denied` 或 `NotFound` | 无权或不存在，读数不渲染，没有重试按钮 |
| `Err`，kind 为 `Failed` 或 `Unconfirmed` | `Unable to load` 加「Retry」按钮，只重取这一块；刷新时已有读数的卡片保留读数并标过期 |
| 开始取数后超过 `WIDGET_LOAD_TIMEOUT`（5 秒）还没返回 | `Loading timed out` 加「Retry」按钮；刷新时已有读数同样保留并标过期 |
| `Err`，kind 为 `Invalid` 或 `Conflict` | 显示错误自己的文案，带「Retry」按钮，读数撤下 |

进入页面时首屏先显示加载中的卡片，各卡片在后台并发取数，取完一块填入一块；卡片各自计期限，到点没取完的卡片显示加载超时，页面照常打开；并发上限和期限的缺省值、覆盖方法与计算见 [Fly 的仪表盘](FLY.md#仪表盘)。`load` 用 `with_updated_at(SystemTime::now())` 记下取数时刻，卡片页脚写「更新于」加这个时刻，按查看者的时区显示。render 只读取好的数据。计数交给 `Store::count`，第 7 节换成 SQL 版本后它是一条 `COUNT` 查询，不把文章行读进进程。合同见 [Fly 的仪表盘](FLY.md#仪表盘)，带租户条件与金额汇总的可运行版本见 [fly-tenant 示例](../examples/fly-tenant/README.md)。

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

`Panel` 统一注册页面、生成导航、检查入口权限并转发内层组件的完整生命周期。应用不需要编写包装组件。`register` 失败必须终止启动，不能使用部分注册的路由。`LivecellPlugin::new()` 已装好 SDUI 的通知渲染器，`Article saved` 这类通知会自动消失、限条数并排队，关闭键按 page 语言显示；要换成自己的渲染器时调 `LivecellPlugin::with_notification_renderer`。`PublicDemoAccess` 只适合本节的公开临时数据，第 7 节换成按账户与租户判定的 `FlyAccounts`。

`#[kxed::main]` 建好 Tokio runtime，`App::new()` 不写配置代码也会读工作目录的配置文件与 `KXED__*` 环境变量。不写任何配置时进程监听 `127.0.0.1:8080`，日志与 plugin 报错都打到 stdout；其余缺省行为列在 [配置参考的进程缺省行为](CONFIGURATION.md#进程缺省行为)。

## 4. 跑起来

```bash run
cargo run
```

另开一个终端，确认首页、文章列表与不存在的详情页：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/articles
curl --silent http://127.0.0.1:8080/articles | grep -o 'Ship the admin panel' | head -n 1
curl --silent http://127.0.0.1:8080/articles/999 | grep -o 'Back to Articles' | head -n 1
```

预期输出。首屏 HTML 总是 200，不存在的记录渲染成带返回入口的 404 结果页：

```text output
200
200
Ship the admin panel
Back to Articles
```

在浏览器打开 `http://127.0.0.1:8080/`，页面上是：

- 左侧固定侧栏：品牌名 `Newsroom`，`Dashboard` 与 `Articles` 两个入口，当前页处于激活态；
- 顶栏：侧栏折叠按钮和主题开关。存在多层导航，或进入详情、编辑与新建页时显示面包屑，桌面折叠偏好与主题选择保存在浏览器 localStorage；
- 内容区：页头 `Dashboard`、说明 `Articles in this newsroom.` 与右侧的 `Refresh` 按钮，下面一块 `Articles` 卡片写 `All articles` 3 与 `Published` 1；点 `Refresh` 重新取数，新建或删除文章后数字随之变化。

点侧栏的 `Articles`：地址变成 `/articles`，页面不整页刷新，只有内容区被 morph 成文章列表。列表里有 `Title`、`Status`、`Body` 三列，`Title` 与 `Status` 表头可排序，工具条上有搜索框，每行末尾一个删除按钮，页头右侧是 `New Article` 主按钮。

在搜索框里输入：搜索词写进地址栏的 query，刷新与浏览器回退都停在同一份结果上。表格状态不从进程内存恢复，换进程重挂后仍是同一页。

点某一行：进入 `/articles/{id}/edit`，顶栏面包屑是 `Articles / Edit <标题>`，点 `Articles` 回到列表。表单单列限宽，底部依次是 `Save` 主按钮与 `Cancel`。改完 `Save` 落到 `update()`，弹出通知 `Article saved`。标题清空再保存会被 `validator()` 拦下，字段下方出现错误文案，`update()` 不会被调用。详情地址 `/articles/{id}` 使用 `infolist()` 在带边框的纸面上平铺 `Title`、`Status`、`Body` 三个只读字段，页头右侧是 `Edit` 主按钮。

点 `New Article` 进 `/articles/create`，填标题后 `Create` 落到 `create()`，通知 `Article created`，随后跳回列表页。行末的删除按钮先在旁边弹出 `Delete this article?` 确认，焦点落在 `Cancel` 上，点 `Delete` 才落到 `delete()`。

还没有文章时，列表位置显示 `Nothing here yet` 空态和 `New Article` 入口；搜索没有结果时表格保留，空行提示 `No matching records` 并给出 `Clear filters`。空态句子不代入资源名，页头已经写明是哪一页。打开不存在的 `/articles/999` 得到 404 结果页和 `Back to Articles`，无权访问得到 403 结果页，service 读取失败得到带 `Try again` 的错误结果页。

按钮、页头、通知与校验文案由 Fly 与 SDUI 的内置目录给出，有 `en` 与 `zh-CN` 两种语言。默认只协商 `en`；要按浏览器语言显示中文时，只在 `config/i18n.toml` 写 `supported = ["en", "zh-CN"]`（要让中文作默认时再写 `default_locale = "zh-CN"`）：`LivecellPlugin::new()` 缺省装好 SDUI 与 Fly 的内置文案，缺省的 SDUI 通知渲染器按 page 语言显示关闭键，不需要接线，也不需要 Panel 实例。语言清单只写在配置里，`supported` 里有内置目录与应用文案都没有的语言时启动失败，报错写明用 `with_messages` 补这种语言的 FTL。登录、两步验证与账户页随同一份配置协商，文案同样来自 Fly 内置目录。

上面这些只覆盖框架自带的文案，资源名、列名、字段名、输入说明与 service 退回的失败文案是应用自己写的，要中文界面时同样翻译：资源名实现 `localized_label(page)` 与 `localized_plural_label(page)`（`label()` 仍决定路由 `/articles`），列名、字段名与 service 失败的写法见下面的表。

应用的 FTL 只写一份，用 `include_str!` 编译进一份 `static MESSAGES: LazyLock<Builtin> = LazyLock::new(|| Builtin::new(&[("en", EN_FTL), ("zh-CN", ZH_CN_FTL)]).expect(..))`，在 `main` 里交给 `LivecellPlugin::new().with_messages(&MESSAGES)?`，同一处接线装好 SDUI 与 Fly 的内置文案和这份应用文案。之后应用文案都从 `MESSAGES` 取，按文案在哪里变成字符串选方法：

| 用在哪里 | 写法 |
| --- | --- |
| 列名、字段名、输入说明、品牌名这类组件属性 | `MESSAGES.label(key)`，render 时按页面语言解析 |
| Fly 页面的 `heading`、`submit_label`，`TenantRole::label` 与动作的 `success_notification` 这类收 `Text` 的参数 | `Text::msg(key)`，`TenantRoles::ROLES` 这样的 `const` 里也能写 |
| service 退回的失败 | `ResourceError::translated(kind, MESSAGES.message(key))`，带着目录条目到页面再解析 |
| 资源名钩子 `localized_label(page)`、`localized_plural_label(page)` 与 `record_label(record, page)` | `MESSAGES.text(page, key)` |
| 自己写的组件在 render、mount、事件、只读 query 与 schema 闭包里直接要字符串 | `MESSAGES.text(&ctx, key)`，`ctx` 是 `RenderCtx`、`&mut MountCtx`、`&mut EventCtx`、`&mut QueryCtx` 或 `&ClosureCtx` 都同一写法 |
| API handler | handler 参数写 `language: RequestLanguage`，取文案写 `MESSAGES.text(&language, key)`，它与页面同样按 `kxed_locale` cookie 与 `Accept-Language` 在 `i18n.supported` 里协商 |
| Task、命令这类没有请求的入口 | `MESSAGES.text(&ctx.livecell()?.language(locale), key)`，`locale` 是提交时记下的语言标签解析出的 `Locale` |

组件属性也收 `Text::msg(key)`（`Text` 实现了 `IntoClosure<String>`），两种写法只在页面语言不在应用目录里时不同：`MESSAGES.label` 回到 `MESSAGES` 自带的英文，`Text::msg` 只查应用目录里这种语言，查不到时显示 key，所以组件属性写 `MESSAGES.label`。自己写 `LiveComponent::render` 时，`ctx.t(key)` 取到的也是这同一份文案。页面之外的两种写法与协商规则见 [Livecell 页面之外的界面语言](LIVECELL.md#页面之外的界面语言)。

同一个应用还要用 `language.t(key)` 从 FTL 目录取普通 JSON 接口的文案时，另注册 `I18nPlugin`，它读 `i18n.dir` 下的 `<locale>/*.ftl`，`RequestLanguage` 随之取这个目录。把 `EN_FTL`、`ZH_CN_FTL` 的 `include_str!` 指向这个目录里的文件，两边就共用同一组 FTL。语言清单只有 `i18n.supported` 与 `i18n.default_locale` 一份，页面、账户页与 `RequestLanguage` 都按它协商。完整接线见 [fly-tenant](../examples/fly-tenant/README.md) 与 [Fly 合同](FLY.md#界面语言)。

## 5. 四个页面各自要什么

`routes()` 默认把 `plural_label()` 规整成路径，`Articles` 得到 `ResourceRoutes::new("/articles")`；地址要固定或嵌在父记录下时自己实现 `routes()`。四条路由由它派生：`index_pattern()`、`create_pattern()`、`view_pattern()` 与 `edit_pattern()` 各给一条，`patterns()` 按注册顺序一次给全四条。每个页面骨架只调用契约里它需要的那几个方法，缺哪个就补哪个。

| 页面 | 路由 pattern | 调用的契约方法 |
|---|---|---|
| `ListPage` | `/articles` | `access`（`None` 检查列表与新建，当前页每行再按 `Some(id)` 检查）、`table`、`table_defaults`、`tree_parent`、`list`、`records`、`key_field`、`plural_label`、`label`、`localized_plural_label`、`localized_label`、`delete`、`actions`、`authorize_action`、`run_action`；地址带 `trashed=1` 的回收站另调 `list_deleted` 与 `restore` |
| `CreatePage` | `/articles/create` | `access`（`None`）、`form`、`blank_form`、`mount_form`、`validator`、`dehydrator`、`create`、`label`、`plural_label`、`localized_label`、`localized_plural_label`、`actions`、`authorize_action`、`run_action` |
| `ViewPage` | `/articles/{id}` | `access`（`Some(id)`）、`find`、`record_value`、`infolist`、`record_label`、`label`、`plural_label`、`localized_label`、`localized_plural_label`、`delete`（记录放行 `Delete` 时）、`actions`、`authorize_action`、`run_action` |
| `EditPage` | `/articles/{id}/edit` | `access`（`Some(id)`）、`find`、`record_value`、`mount_form`、`form`、`validator`、`dehydrator`、`update`、`delete`、`record_label`、`label`、`plural_label`、`localized_label`、`localized_plural_label`、`actions`、`authorize_action`、`run_action` |

表里的方法按有没有默认实现分两组。

没有默认实现、每个 Resource 都必须写的：`label`、`form`、`access`、`find`，`list` 与 `records` 二选一（两者都不写时列表页报错），以及 `Record`（要实现 `Serialize`）与 `Id` 两个关联类型。

有默认实现的：

| 方法 | 默认行为 |
| --- | --- |
| `routes` | 由 `plural_label` 规整成路径 |
| `plural_label` | 同 `label` |
| `localized_label`、`localized_plural_label` | 不按 locale 翻译，分别取 `label` 与 `plural_label` |
| `record_label` | 按 page locale 的 `localized_label` |
| `key_field` | `"id"` |
| `table` | `Table::from_schema`：`form()` 的每个顶层字段一列文本，敏感字段不成列 |
| `record_value` | 记录序列化后只取 `key_field` 与 `form()` 的顶层字段，其他列不进 store |
| `table_defaults` | `TableQuery::new()` |
| `tree_parent` | `None`，不渲染成树形表格 |
| `infolist` | `form()` 的每个顶层字段一条文本 entry，敏感字段不展示 |
| `validator`、`dehydrator` | 从 `form()` 派生：服务端执行字段规则，disabled、readonly、不可见字段与表单外的键不进提交面 |
| `record_id` | `record_value` 里 `key_field` 的文本按 `FromStr` 解析 |
| `blank_form` | 空对象 |
| `mount_form` | 原样返回初始值 |
| `actions` | 空列表 |
| `authorize_action` | 一律返回 `false` |
| `run_action` | 返回 `Failed`，页面提示「这项操作还没有开放」，并写一条 warn 写出 Resource 与动作 key |
| `create`、`update`、`delete` | 同 `run_action` 返回 `Failed`；只读 Resource 的 `access` 不放行写入，不用实现 |
| `list_deleted`、`restore` | 同 `run_action` 返回 `Failed`；`access` 不放行 `ResourceOperation::Restore` 时列表页没有回收站，不用实现 |

本教程的列表要排序、搜索与徽标，因此自己实现 `table`；`store.rs` 的行里带着 `tenant`，默认的 `record_value` 只取 `id` 与表单字段，租户列不会进入浏览器可见的 store。详情页要展示表单外的字段（例如创建人）时，同时实现 `record_value` 与 `infolist`。

几个方法的调用方式与页面骨架的名字不完全对应：

- `access` 每次 mount、event 与列表取数都会重新调用。`ListPage` 先用 `None` 检查列表权限，取回当前页后再对每一行用 `Some(id)` 调一次，行链接、行内删除与行动作按这一份结果显示；`CreatePage` 用 `None` 检查新建权限；`ViewPage` 与 `EditPage` 用 `Some(id)` 分别检查查看与修改权限，页头的编辑、删除入口再读同一份结果里的 `Update`、`Delete`。默认没有权限，`access` 是必须自己写的方法。各授权入口何时用见 [授权入口对照](AUTH.md#授权入口对照)。
- `actions` 声明的动作在四个页面都会被装进页头或行操作，`authorize_action` 在生成可见性和执行前各检查一次，`run_action` 执行。`actions()` 留空时这三个方法都不会被调用；声明了动作却不实现 `authorize_action`，动作会被全部隐藏。执行成功后弹出的通知写 `ResourceAction::success_notification(Text::msg("article-published"))`，目录里写 `article-published = 已发布文章`，写出对象与结果；不写时是通用的「操作已完成」。
- `delete` 同时被 `ListPage` 的行内删除、`EditPage` 的页头删除与 `ViewPage` 的页头删除调用，三处都只在这条记录放行 `Delete` 时出现；`CreatePage` 不删除。
- `table_defaults` 与 `tree_parent` 只有 `ListPage` 读取：前者给初始分页、排序与筛选（键登记了 `TableFilter` 的默认筛选用户可以改写或清掉，结果为空时列表留在表格里给出清除筛选；没登记的是固定的列表范围），后者返回父字段名时列表按 parent_id 渲染成树形表格。关联页面里的列表同样采用它们。
- `list` 与 `records` 不是由页面直接调用，而是经 `ListPage` 内部的数据源包装，每次都先按当前 viewer 重新检查列表权限：取一页调 `list`（默认转给 `records` 数据源的 `load`），树形子行与展开行的 `detail` 每次用当前 viewer 重新取一次 `records` 数据源。
- `record_id` 在四个页面骨架里都不被读取，创建后的跳转直接用 `create` 返回的 `Id`。
- 导出与导入：`actions()` 里放 `ExportAction::make()` 与 `ImportAction::make()`，`authorize_action` 对 `"export"`、`"import"` 返回 `true` 时列表页头出现这两个按钮；导出用列表此刻的筛选、排序与搜索下载 CSV，导入按列名对应 `form()` 的字段逐行调用 `create`。两条下载与上传路由只为在 `FlyAccountPlugin::with_panels` 里注册的 Panel 挂载，合同见 [Fly 合同的导出与导入](FLY.md#导出与导入)。
- 回收站：实体启用了审计（`SeaOrmStore::with_audit`）时删除是软删除，`list_deleted` 与 `restore` 分别转给 `SeaOrmStore::list_deleted` 与 `restore`，`access(viewer, None)` 再放行 `ResourceOperation::Restore`，列表页头就有「回收站」；`access(viewer, Some(id))` 要对已删除的 id 也作答并放行 `Restore`，回收站里这一行才有恢复按钮。完整合同见 [Fly 合同的回收站](FLY.md#回收站)。

`Panel::resource` 注册全部四页。需要自定义页面组合时可以使用 `Panel::page` 与 `Panel::hidden_page` 分别注册导航入口和隐藏页面；导航入口只该给部分人看时用 `Panel::authorized_page`，多传一个按 viewer 返回 `Result<bool, String>` 的判定，页面自己仍要拒绝不该进来的 viewer。`page` 的名字可以是固定文案，也可以是 `Label::new(|page| ..)`：闭包收页面语言，与本节 `Home` 的 `localized_label(page)` 同形，每次进入页面时求值。侧栏图标与 Resource、仪表盘契约上的 `icon()` 是同一个槽位，在 `Label` 上接 `.icon(html)` 设置，例如 `Label::new(|_page| "Dashboard").icon(Html::text("D"))`，`Label` 与 `Html` 分别从 `kxed::plugins::livecell::fly` 与 `kxed::plugins::livecell::sdui` 引入。

`Panel::resource` 注册的四页按 `access` 决定页面骨架，没有另外的开关：整行链接去编辑页，这一行不放行 `Update` 而放行 `View` 时去详情页，两者都不放行时没有链接，只放行 `View` 的只读 Resource 因此照样能从列表点进详情；行内删除与详情、编辑页头的删除只在这条记录放行 `Delete` 时出现，编辑入口只在放行 `Update` 时出现。要让 Panel 里的某个动作不出现，就在 `access` 里不放行它，服务端同时拒绝直接调用。

不经 `Panel::resource`、自己用 `Panel::page`、`Panel::hidden_page` 或 `runtime.page` 组页时，页面骨架另有几个 builder，只用来藏掉 `access` 已经放行的入口。`ListPage::record_target` 改整行链接的首选目标：`RecordTarget::Edit`（默认值）去编辑页、不能编辑时退到详情页，`RecordTarget::View` 只去详情页，`RecordTarget::None` 不添加链接；链接所指向的页面必须同时注册。

页头与行内的动作同样可以摘掉：`ListPage::without_row_delete()` 去掉行内删除，`ViewPage::without_edit()` 去掉详情页的编辑入口，`ViewPage::without_delete()` 与 `EditPage::without_delete()` 去掉详情页与编辑页的删除；摘掉的删除同时拒绝直接事件调用。

本教程不写 `validator()` 与 `dehydrator()`：标题的 `Rule::required()` 与 `min_length(3)` 在服务端照样执行，浏览器多塞的键（例如 `role`）进不了 `create` 与 `update`。`.child(Html)` 里预先渲染好的字段不在派生范围内。要多校验或少收一个字段时，在 `Validator` 与 `Dehydrator` 上用 `field` 追加或替换字段、用 `without` 去掉字段，派生规则见 [Fly 合同的 Resource 与页面](FLY.md#resource-与页面)。

表单规则之外的服务端二次校验（唯一性以外的业务约束、跨字段关系）在 service 里做，失败时返回 `ResourceError::invalid(message).on_field(name)`。用 `on_field` 标了字段的错误不论种类都只落在该字段下方，不另发通知，表单与输入保留；唯一约束冲突用 `ResourceError::conflict(message).on_field(name)`，文案同样落在冲突的字段下方。不标字段的服务错误显示在提交按钮上方的常驻提示里，下一次提交时清除。service 也会被表单以外的入口调用（种子、运维命令、测试），写入前要跑字段规则时复用字段上的同一组 `Rule`，不在 service 里再写一遍上限：

```rust
ResourceError::validate(&Validator::from_schema(Self::form()), data, viewer)?;
```

`ResourceError::validate` 收 service 拿到的同一个 `viewer`，按 viewer 显隐的字段与表单得出同一结论，把全部不合格字段一次退回，表单里每个字段下方各显示自己的文案；文案是 `Validator` 的内置英文，表单入口在调用 service 之前已经按页面语言校验过同一组规则，这一步只拦表单以外的入口。[fly-tenant](../examples/fly-tenant/README.md) 的 `orders::form::draft` 按上面的写法调用 `ResourceError::validate`。

已知请求语言的入口（API handler、导入任务）改用 `ResourceError::validate_localized` 多传一个界面语言：API handler 传参数 `language: RequestLanguage` 的 `&language`，`viewer` 取参数 `viewer: RequestViewer` 的 `&viewer`，与页面同一个可信 viewer，不从 `Identity` 逐项拼 guard 与租户；导入任务传 `&ctx.livecell()?.language(locale)`，规则文案与字段名按这种语言和应用目录取，与页面上一致：

```rust
ResourceError::validate_localized(&Validator::from_schema(Self::form()), data, viewer, &language)?;
```

## 6. 生命周期与部署

`render` 是同步的，取数只能在 `mount`、event 与只读 `query` 中做。导航可见树、表格记录与详情数据必须提前准备好。Fly Panel 在挂载和事件处理中准备导航，并在进入内层组件前重新检查权限。直接使用 SDUI 的应用可以组合 `Navigation` 与 `PanelLayout`，自行定义页面和授权流程。

`MountReason::Initial` 表示业务首次进入。`Navigate` 是 SPA 换页，`Remount` 是换进程重建，两者都会再执行 `mount`。在 `ResourceContract::mount_form(viewer, reason, form)` 中，首次进入的副作用应只在 `reason == MountReason::Initial` 时执行。该条件不能保证业务操作全局唯一；重挂期间旧 page 与新 page 可能同时存活，service 仍需通过持久幂等键或条件写防止重复副作用。需要串行实体状态时使用 Resident，并遵守其存储 fence 合同。

N>1 部署下 `UploadHandler` 必须写全集群可读的共享存储。page 状态在持有它的进程内存里，上传票据却可能由任意接入节点发起，写进程本地目录会静默成功而另一个节点读不到。S3 兼容对象存储可以直接用 facade feature `livecell-object-store` 的 `ObjectStoreUploads`，共享卷或其他集中存储也可以，本地相对路径不行；文件字段的 token 由浏览器写回，要按 [租户权限与数据条件](FLY.md#租户权限与数据条件) 挂 `verify_token`；`livecell.assets.local_dir` 指向的本地覆盖目录内容同样必须全集群一致，否则同一个资产 URL 会在不同进程返回不同内容。可运行样例是 [livecell-cluster](../examples/livecell-cluster/README.md)：共享目录模式用 `livecell_cluster.upload_token_secret` 派生的 `UploadTokenKey` 签发 token，`object-store` feature 的 token 密钥缺省从 `app.key` 派生，也可以显式写 `livecell.uploads.token_key`，两种模式的文件字段都挂 `verify_token`。部署时要逐项核对的清单见 [Livecell 多进程](../deploy/README.md#livecell-多进程)。

组件树不执行 SQL。`RecordSource::load(&TableQuery)` 提供表格数据；`ResourceContract` 的 `find`、`create`、`update`、`delete` 调用应用 service。框架不从模型元数据推断表单与表格。带审计列的实体用 SeaORM 数据服务 `SeaOrmStore` 时必须启用审计，删除变为软删除，见 [审计与软删除](FLY.md#审计与软删除)。

Fly 在每次页面加载、事件和列表查询时检查 `access`。`list`、`records` 与四个数据操作接收可信 `Viewer`，service 必须在每条查询、总数统计与写入中包含租户条件。

### 服务端事件刷新页面

Panel 里的自定义页实现 `LiveComponent::info`，业务数据变化时就能刷新。`mount` 里订阅 topic（例如 `ctx.subscribe(format!("orders:{tenant}"))`），`info` 按消息重新取数存进组件，返回后页面按当前 viewer 整页重渲染。Panel 把消息转给页面之前会复查权限，没有权限时摘除该页。业务 Event 在 `#[on]` 订阅里转成刷新：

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

缺省订阅只在一个进程执行，`publish` 的集群扇出把消息带到其余节点。合同见 [LIVECELL 第 10 节](LIVECELL.md#10-通知和-realtime)。

## 7. 登录、账户与租户

前面的 `PublicDemoAccess` 让任何人都能进 Panel。真实后台要先登录、按租户隔离数据，再按角色决定能做什么。Fly 把这件事拆给三个部件：

| 部件 | 负责 |
|---|---|
| `AccountService`（参考实现 `SeaOrmAccountService`） | 账户表、密码哈希、登录限流、TOTP、成员资格与安全戳的持久化 |
| `FlyAccounts` | 把 `AccountService` 接成 Auth 的账户 validator 与 Panel 的 `PanelAccess`，每次授权都重新读取成员角色 |
| `FlyAccountPlugin::seaorm` | 注册登录、两步验证、账户与租户切换路由；可撤销的认证记录与 cookie session 存进同一个库，启动时建表；成员角色就是授权用的角色 |

认证只有用户名、密码与可选 TOTP，没有邮件，因此不提供密码重置邮件、邮箱验证与邮件 MFA。开户、把账户加入租户与替忘记密码的用户重置密码都用同一个 binary 的 `fly` 命令，见[验证](#验证)一节与 [Fly 合同的账户运维命令](FLY.md#账户运维命令)。

本节把账户、认证记录、session 与文章放进同一个 SQLite 文件，Panel 挂到 `/t/{tenant}` 下，租户只取自登录 session，URL 里的租户段要与它一致。

### 依赖与配置

`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["livecell-fly-seaorm", "seaorm-sqlite", "seaorm-migration", "security"] }
```

| feature | 提供 |
|---|---|
| `livecell-fly-seaorm` | `SeaOrmAccountService` 与账户、租户、成员表的迁移；`FlyAccountPlugin::seaorm`，认证记录与 session 存进同一个库 |
| `seaorm-sqlite`、`seaorm-migration` | SeaORM 的 SQLite 驱动、`SeaOrmPlugin` 与迁移框架；认证记录、session 存储与 Fly 的 SeaORM 数据服务随之用同一驱动，不再单独开 `auth-*`、`session-*` |
| `security` | `SecurityPlugin`：CSRF、WebSocket Origin、安全响应头、按来源限流，以及登录来源采信哪个地址 |

本教程的限流按进程计数，不需要 Redis。多进程部署要让各进程共用限流计数时见 [扩容指南的扩容前后对照](SCALING.md#扩容前后对照)。

账户路由由 `FlyAccountPlugin` 自动登记为匿名，其他路由默认要求登录，不用写 `auth.anonymous_paths`。路径冲突、与 `AuthorizationPlugin` 同用时的配置和预检范围见 [Fly 账户与会话](FLY.md#账户与会话)。

登录失败按账户和来源分别计数，来源是 Security 按 `security.trusted_proxy.policy` 还原的 `ClientIp`。`peer` 取连接对端，适合客户端直连本进程；进程前面有同机反向代理时要改成 `forwarded_headers`，见本节末尾的[部署到反向代理之后](#部署到反向代理之后)。`security.max_body_bytes`、`server.http.max_body_bytes` 与 Livecell 上传上限的默认值都是 2 MiB，本教程不用改；调大上传上限时同时调大另外两项，否则 `LivecellPlugin` 拒绝启动。上传上限是 `LivecellPlugin` 实例的构造参数；本教程直接注册 `LivecellPlugin` 实例（见[接线](#接线)），`config check` 预检与启动同样以这条错误失败。

本机开发按 `peer` 运行，写在 local 环境目录里。部署时由清单按拓扑写这个键，不放进 `config/` 的基础配置：基础配置会随 `COPY config` 进入镜像，代理后的部署漏写时就会静默按 `peer` 运行；不写时绑在回环之外的进程预检与启动都失败，见[打包自有应用](../deploy/README.md#打包自有应用)。

新建 `config/environments/local/security.toml`：

```toml
[trusted_proxy]
policy = "peer"
```

本机用明文 HTTP 访问，带 `Secure` 标记的 session cookie 不会经明文回传，登录后马上又回到未登录状态。local 环境把它关掉。部署时设 `KXED_ENV`（例如 `production`），进程就不读这个目录，保持默认值 `true`；没设 `KXED_ENV` 时缺省环境就是 `local`，读到了这个目录的进程绑在回环之外时拒绝启动。

新建 `config/environments/local/session.toml`：

```toml
[cookie]
secure = false
```

`database.url` 没有默认值。服务进程与下文的运维命令都在工程目录下运行，SQLite 的相对路径按工作目录解析，两者读到同一个文件；部署时用 `KXED__DATABASE__URL` 换成全部进程共享的库。

新建 `config/database.toml`：

```toml
url = "sqlite://newsroom.sqlite?mode=rwc"
max_connections = 8
```

服务进程与运维命令会同时打开这个 SQLite 文件，local 环境改用 WAL 日志模式：默认的 rollback journal 下，一个停在读事务里的进程会让其他进程的写入持续 BUSY。`sqlite_journal_mode` 只接受 `sqlite:` 地址，所以写在 local 环境目录里；部署时换成 PostgreSQL 或 MySQL，进程不读这个目录，不会因为它启动失败。

新建 `config/environments/local/database.toml`：

```toml
sqlite_journal_mode = "wal"
```

账户入口读 `fly.accounts` 段。`totp_issuer` 是验证器 App 里显示的服务名，缺省 `kxed`。加密已保存 TOTP 密钥用的密钥不必单独配置：只配应用主密钥 `app.key`，账户入口从它派生，并随 `app.previous_keys` 轮换。`app.key` 与可选的显式 `fly.accounts.totp_key` 都没配，或取值格式不对时，预检与启动都报错，进程不启动，报错不回显取值。全部进程用同一个 `app.key`，生成方式见 [密钥生成](../deploy/README.md#密钥生成)；轮换时新 key 写进 `app.key`、旧 key 移进 `app.previous_keys`，删旧 key 之前运行一次 `fly totp rekey`，步骤见 [Fly 合同的账户运维命令](FLY.md#账户运维命令)。

新建 `config/fly.toml`：

```toml
[accounts]
totp_issuer = "newsroom"
```

本机开发用一把写在 local 环境目录里的固定 `app.key`，服务进程与运维命令读到同一个值。这把密钥是公开的示例值，只能用于本机；部署时设了 `KXED_ENV`，进程不读这个目录，由 `KXED__APP__KEY` 给出各环境自己生成的密钥。

新建 `config/environments/local/app.toml`：

```toml
key = "ZmVkY2JhOTg3NjU0MzIxMGZlZGNiYTk4NzY1NDMyMTBmZWRjYmE5ODc2NTQzMjEwZmVkY2JhOTg3NjU0MzIxMA=="
```

### 表与迁移

账户表与文章表都用 SeaORM 的迁移框架管理。facade feature `seaorm-migration` 再导出 `kxed::plugins::seaorm::sea_orm_migration`，常用的是 `MigratorTrait`、`MigrationTrait`、`MigrationName` 与 `SchemaManager`。每个迁移有一个唯一名字，`up` 里用 `SchemaManager` 建表，已执行的迁移记在 `seaql_migrations` 表里，重复启动不重做。`SeaOrmAccountService::migrations()` 返回账户五张表的迁移，应用把它们排在自己的 `Migrator` 最前面。

迁移在注册 `SeaOrmPlugin` 时用 `.migrate::<Migrator>(MigrationLock::new("newsroom.migrations"))` 登记。服务进程启动时在发布连接之前执行全部待执行迁移，失败即启动失败；多个进程同时启动时由全集群一致的迁移锁排队，只有一个进程建表。同一个 binary 另有 `./app migrate status`、`migrate up` 与 `migrate down` 三条命令，部署前可以先单独跑 `migrate up`。`migrate down` 只回滚实现了 `down` 的迁移：`SeaOrmAccountService::migrations()` 的三条已经实现（用户名规整那一条回滚时不改动），自己的迁移照着 `up` 写出 `down`。运维命令的进程不自动迁移，`./app stat` 这样的只读命令不会改表结构。各数据库的取锁方式与 MySQL、TiDB 上 DDL 隐式提交的边界见 [SeaORM plugin 的业务表迁移](../plugins/seaorm/README.md#业务表迁移)。

认证记录（`kxed_auth_subjects`、`kxed_auth_records`）与 session（`kxed_session_records`）三张表不进 `Migrator`，由下文的 `FlyAccountPlugin::seaorm` 在启动时建出。

演示用的三篇文章写成 `Seeder`，注册 `SeaOrmPlugin` 时用 `.seed::<db::DemoSeeder>()` 登记，由 `cargo run -- db seed` 写入，改过迁移的开发库用 `cargo run -- migrate fresh --seed` 重建，`fresh` 连同 `fly_` 开头的账户表一起删掉，之后要重新开户；服务进程启动时只迁移、不执行 seeder。表结构必需、所有环境都要有的初始行（例如固定字典）才写进迁移。规则与 Laravel 的对照见 [迁移与演示数据](guide/20-migrations.md#演示数据)。账户不写进 seeder，开户用 `fly` 命令，见[验证](#验证)。

新建 `src/db.rs`：

```rust
use crate::store::entity as article;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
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

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = SeaOrmAccountService::migrations();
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

`store.rs` 换成 SQLite 版本，方法签名不变，`articles.rs` 不用改。`tenant` 只信登录 session 里的用户与租户，再到成员表里确认这个用户仍属于该租户，被移出租户的用户下一次请求就看不到数据。每条查询、更新与删除都带 `tenant_id` 条件，别的租户的 id 与不存在的 id 一样返回「没有这一行」。SeaORM 返回的 `DbErr` 直接用 `?` 转成 `ResourceError`：拿不到连接时是可重试的 `Failed`，写入可能已经生效时是 `Unconfirmed`，页面提示先核对再重提，唯一约束冲突是 `Conflict`。库错误原文只进日志，完整映射见 [Fly 合同的可选 SeaORM 数据服务](FLY.md#可选-seaorm-数据服务)。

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

`Panel` 用 `FlyAccounts` 代替 `PublicDemoAccess`，挂到 `/t/{tenant}` 下。`FlyAccountPlugin::seaorm(base, home)` 一个入口接好账户：`base` 是账户路由前缀，`home` 是选好租户后进入的页面。它把认证记录与 session 存进账户表所在的库，多个进程打开同一个库就共享登录态。多进程部署时限流等进程内数据怎么共用，见 [扩容指南的扩容前后对照](SCALING.md#扩容前后对照)。

账户 service 与文章的 `Store` 要连上库才能构造。`SeaOrmPlugin::new()` 在 start 时按 `database` 段建池并发布连接，账户入口在它之后启动，用这个连接和从 `app.key` 派生的 TOTP 加密密钥构造账户 service，再调 `with_panels` 的回调：回调拿到账户句柄与连接池，构造 `Store` 与 `Panel`，用 `livecell.runtime()` 取得的 `LivecellRuntime` 注册页面，这个句柄与已注册的 plugin 共用同一张页面表。

`src/main.rs` 的完整内容是：

```rust
mod articles;
mod db;
mod home;
mod store;

use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{style, FlyAccountPlugin, Layout, LivecellPlugin};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let livecell = LivecellPlugin::new().with_layout(Layout::new().with_styles([style!(file: "assets/app.css")]));
    let pages = livecell.runtime();
    let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/articles")?.with_panels(move |ready| {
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

`main` 只有一条路径，全部 plugin 直接用 `plugin` 注册。`FlyAccountPlugin::seaorm` 一个 plugin 同时承担 Session 与 Auth：排在 `SeaOrmPlugin` 之后启动，在它的库上建 `kxed_auth_subjects`、`kxed_auth_records` 与 `kxed_session_records` 三张表，审计 id 列的类型取 `audit.actor_id_type`，与 Task 等内部表一致，所以应用不再单独注册 `SessionPlugin` 或 `AuthPlugin`。它自带数据库 session store，`session.backend` 不写或写 `database`，写 `memory` 或 `redis` 时预检与启动都报错。`SeaOrmPlugin` 在 shutdown 阶段关池，那时全部 plugin 的 drain 已经结束，在途请求与后台任务都已收尾。

`with_panels` 的回调在服务进程与每条启动档命令（`./app fly ..`、`migrate ..`、`task ..` 与应用自己的命令）的 start 里执行一次，离线命令（`config check`、`config show`、`routes`、`about` 等）不执行 start，也就不执行回调。回调里只构造与注册，不写数据：演示数据写成 `Seeder`、由 `db seed` 写入，所有环境都要有的初始行写进迁移，见[表与迁移](#表与迁移)。回调返回错误时启动失败，已启动的部分按回滚收尾。`./app routes` 列出 `/account/*` 这九条账户路由，不列出回调里注册的 Panel 页面。

后台用户的角色就是当前租户的成员角色：入口缺省把成员角色接成账户 guard 的授权来源，handler 里写 `ctx.require_role("admin").await?` 判的是当前租户里的角色，每次检查都重读成员表；`Store` 里的 `FlyAccounts::member_role_of(&viewer)` 读的是同一份数据。要换成自己的角色与权限来源时写 `.with_access(roles)`（`roles` 实现 `GuardAccess`，写法见 [认证教程的角色与权限](guide/13-auth.md#角色与权限)）。

要让租户 admin 在后台管成员、让运维在后台开户，在上面的 `main` 里加三处：把租户角色按权限从高到低写成一个实现 `TenantRoles` 的类型，在账户 plugin 上登记角色与运维范围，在回调里取两个页面交给 `Panel::resource`：

<!-- 不编译：这是上面 main 的改法，只列改动的部分，可编译的完整接线见 examples/fly-tenant/src/main.rs -->
```rust,ignore
use kxed::plugins::livecell::fly::account::{Operators, TenantRole, TenantRoles};

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[TenantRole::manager("admin"), TenantRole::new("member")];
}

let operators = Operators::new("ops", ["operator"]);
let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/articles")?
    .with_roles::<Roles>()
    .with_operators(operators)
    .with_panels(move |ready| {
        let accounts = ready.accounts();
        let store = store::Store::new(ready.connection(), accounts.clone());
        let articles = articles::Articles::new(store.clone());
        let members = accounts.members_resource::<Roles>()?;
        let users = accounts.users_resource::<Roles>()?;
        Panel::new("newsroom", "/t/{tenant}", accounts)
            .tenant_parameter("tenant")
            .brand(Brand::make("Newsroom"))
            .dashboard("/", move || home::Home::new(store.clone()))
            .resource(articles)
            .resource(members)
            .resource(users)
            .register(&pages)?;
        Ok(())
    });
```

侧栏多出「成员」与「用户」两项：

- 成员页的列表、加入已有账户、改角色与移出都按调用者在当前租户的角色判定，角色从 `Roles` 里选，管理员授予不了高于自己的角色，租户里最后一个管理员不会被降级或移出。页面上的角色名就是 `admin` 与 `member`；接了应用文案目录（[4. 跑起来](#4-跑起来) 末尾的界面语言说明）之后写 `TenantRole::manager("admin").label(Text::msg("role-admin"))`（`Text` 从 `kxed::plugins::livecell` 引入，与按钮的 `submit_label(Text::msg(..))` 同一种值），目录里写 `role-admin = 管理员`，页面按语言显示这个角色名；不分语言的字面角色名写 `label(Text::literal("Owner"))`，`ROLES` 是 `const`，只能写这一种；几种写法的分工见 [LIVECELL 的界面语言](LIVECELL.md#界面语言)。
- 用户管理页（导航上的「用户」）负责全站开户、开通租户、停用、重置密码与删除，只给运维租户 `ops` 里的 `operator`。运维租户与运维角色单独开设，不复用业务租户和它的 `admin`；运维角色与 `Roles` 里的角色同名、或 `Roles` 里没有 `TenantRole::manager` 时 `config check` 与启动都报错。
- `with_roles` 也让 `fly member update` 与 `fly member remove` 知道哪些是管理员角色，命令不用写 `--manager-role`；`fly member add` 与 `update` 的 `--role` 只收 `Roles` 里的角色（运维租户 `ops` 另收 `operator`），写错时以 64 退出并列出可选值。自己写邀请接口时用 `accounts.admin_of(&viewer).await?.add_member(..)`，它从登录者的 viewer 取得调用者再交给 `admin_for`（写法见下面的 handler），角色清单与授予上限和成员页相同，越权是 403 `fly_account_denied`，逐个写入方法的判定见 [Fly 合同的参考实现](FLY.md#参考实现-seaormaccountservice)。Seeder 不代某个登录者写入，用 `admin()?`，只核对角色清单。

邀请接口是普通 HTTP handler，没有 Livecell 上下文，登录者的 viewer 取 handler 参数 `RequestViewer`，与页面同一个可信 viewer；被邀请的账户从请求体按用户名查，不收客户端传来的调用者 id。可编译、带用例的完整写法在 [fly-tenant 示例的 invite.rs](../examples/fly-tenant/src/invite.rs)，handler 的主体是：

<!-- 不编译：handler 片段，Invite 是应用的请求体类型，路由挂在 /api/t/{tenant}/invite 上；可编译版本见 examples/fly-tenant/src/invite.rs -->
```rust,ignore
async fn invite(ctx: AppCtx, viewer: RequestViewer, Path(tenant): Path<String>, Json(invite): Json<Invite>) -> Result<StatusCode, AppErr> {
    let accounts = ctx.fly_accounts()?;
    let admin = accounts.admin_of(&viewer).await?;
    let user = admin.require_user_id(&invite.username).await?;
    admin.add_member(user, &tenant, &invite.role).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

未登录是 401 `unauthorized`；viewer 不属于账户所属 guard，或凭据是 abilities 不含 `*` 的 token（收窄的 token 不带租户角色）时是 403 `fly_account_denied`，越权同为这个 code，文案说明权限不足、什么都没改。

开放自助注册时在账户 plugin 上加一行 `.with_registration()`（写在 `FlyAccountPlugin::seaorm(..)?` 之后），`/account/register` 页面随之匿名可达，登录页出现「Create an account」链接；不加这一行就没有这条路由。注册页收用户名、密码与确认密码，与登录占同一份来源额度，开户后直接登录并轮换 session ID。新账户不加入任何租户：把匿名注册者加进一个已有的共享租户，等于把这个租户的数据开放给所有人；新账户登录后落到账户页，由租户管理员经上面的邀请接口加入。规则全文见 [FLY 的自助注册](FLY.md#自助注册)。

SPA 或移动端要 JSON 注册时写一个匿名 handler，调同一个入口 `FlyAccounts::register`，它在一处完成来源限流、开户与 cookie 登录。路径写进 `auth.anonymous_paths`（`auth.default_policy` 缺省 `required`，否则匿名请求是 401），handler 再收一个 `session: Session` 参数（`kxed::plugins::session::Session`）。可编译、带用例的写法在 [fly-tenant 示例的 signup.rs](../examples/fly-tenant/src/signup.rs)，路由挂在 `/api/signup`，主体是：

<!-- 不编译：handler 主体，session 是 handler 参数，signup 是请求体；可编译版本见 examples/fly-tenant/src/signup.rs -->
```rust,ignore
let accounts = ctx.fly_accounts()?;
let id = accounts.register(&session, ctx.client_ip(), &signup.username, &signup.password).await?;
```

成功是 201 并返回账户 id，这个 session 随即已登录；用户名被占用是 409 `username_taken`，密码太短是 422 `password_too_short`，超限是 429 并带 `Retry-After`。

部署后用命令开设运维租户与运维账户，这个人登录后打开 `/t/ops/users`：

```bash
./newsroom fly tenant create ops Operations
./newsroom fly user create olivia
./newsroom fly member add ops olivia --role operator
```

两页的规则见 [Fly 合同的内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)，接线示例是 [`examples/fly-tenant/src/main.rs`](../examples/fly-tenant/src/main.rs)。

用户管理页每行另有「以此用户身份」，运维排查某个用户看到的页面时用它。它只在应用登记了 `Policy<AuthPrincipal>` 并对 `"impersonate"` 放行时生效：在 `App::new()` 上加 `.policy::<AuthPrincipal>(..)`，规则同时约束两头：操作者当前租户是 `ops` 且角色是 `operator`，目标不是运维也不是角色更高的账户，否则任何一个运维都能借它取得别的运维的全部权限；运维账户那一行不出这个动作。写法见 [Fly 合同的模拟登录](FLY.md#模拟登录)，`examples/fly-tenant/src/impersonation.rs` 是一份完整实现。没有登记时用户页不出现这个动作，直接请求确认页是 500 `policy_not_registered`。模拟期间每个后台页面顶部有横幅，「退出模拟」回到运维自己的账户，期间的修改在审计列里记在运维名下。

运维还要在后台看 Task 积压、暂停与恢复队列、重放与清除死信时，在 `with_panels` 回调里用 `ready.queue_admin()` 取得队列数据面，用 `FlyAccounts::operators()` 读出的运维范围与 `member_role_of` 构造 `QueuesResource` 与 `DeadLettersResource`，交给 `Panel::new("ops", "/ops", accounts)`。olivia 当前租户是 `ops` 时打开 `/ops/queues` 与 `/ops/dead-letters`，其他人打开得到 403 结果页。回调的完整写法与两页的规则见 [Fly 合同的队列页与死信页](FLY.md#队列页与死信页)。开发时要看某个请求执行了哪些 SQL、写了哪些告警，再开 facade feature `inspect` 并注册 `InspectPlugin`，同一个回调里 `ready.request_log()` 返回 `Some` 时把 `RequestsResource` 也交给这个 Panel，地址 `/ops/requests`，写法见 [Fly 合同的请求记录页](FLY.md#请求记录页)。

另有面向 API 的 JWT guard 时再加 `.guard(AuthGuard::new("api")?)` 并设 `auth.jwt.guard = "api"`，两个 builder 与 `AuthPlugin` 的同名方法一致，只在 `seaorm` 与 `database` 返回的 `FlyDatabaseAccountPlugin` 上存在，写在 `FlyAccountPlugin::new` 上编译失败。要自己构造账户 service，或自己选认证存储与 session 后端时，见 [Fly 合同的账户与会话](FLY.md#账户与会话)。

`config check` 预检不连库也不迁移，全部 plugin 都有实例，实例级判定都在预检里：`server.http.max_body_bytes` 与 `security.max_body_bytes` 不小于上传上限，`i18n.supported` 的每种语言都在目录里，CSP 与转发限额合法，`SeaOrmPlugin` 读取校验 `database` 与审计实体（缺 `database.url` 时报错），账户入口要求 `app.key` 或显式的 `fly.accounts.totp_key` 至少配了一项且格式合法、session cookie 是 HTTP-only 且 `path=/`，`with_operators` 登记的运维范围按 `with_roles` 登记的角色核对。`with_panels` 回调里的构造（`Store`、`Panel` 与两个账户页面）只在 start 时执行，预检不覆盖，清单见 [CONFIGURATION 的不在预检范围的项](CONFIGURATION.md#不在预检范围的项)。

`Articles` 与 `Panel` 在回调里构造，那时还没有 `AppCtx`。页面动作要提交 Task、发布 Event 或调用 Resident 时，在 `main` 里与 `runtime()` 一起取 `livecell.app_ctx()` 交给回调，再把这个 `LivecellAppCtx` 交给 service，`run_action` 里写 `self.app.call(|app| async move { app.submit(task).await }).await?`：闭包里调用 `submit`、`emit`，失败按 kxed 的失败分类转成 `ResourceError`，日志只记错误码与失败分类，库错误原文里的连接串与 SQL 不进日志。账户 service 的 `AccountError` 同样能用 `?` 转成 `ResourceError`。写法与失败分类见 [Livecell 页面动作调用 kxed 能力](LIVECELL.md#页面动作调用-kxed-能力)。

日志用 `kxed::tracing`，JSON 用 `kxed::serde_json`。合同与撤销规则见 [Fly 合同](FLY.md#账户与会话) 与 [认证合同](AUTH.md)。

### 验证

数据库、TOTP 密钥与 local 环境的 cookie 设置都已写在配置文件里，启动不用再给环境变量。服务进程启动时执行迁移，建出账户表与文章表，演示文章由下文的 `db seed` 写入：

```bash run
cargo run
```

库里还没有账户。开户用同一个 binary 的 `fly` 命令，它们在另一个进程里连同一个库，服务进程不用停。密码不能写在命令行上：在终端里直接运行 `cargo run -- fly user create alice`，命令不回显地提示输入两次。本篇的步骤要能在脚本里重跑，所以把演示密码写进文件再重定向进去；脚本与 CI 里的真实密码从密码管理器取（`pass show newsroom/alice | cargo run -- fly user create alice`），不要 `echo` 字面量：

```bash exec
printf '%s\n' 'newsroom-demo-password' > password.txt
```

建租户 `acme`、账户 `alice`，再把她加进租户做 `admin`：

```bash exec
cargo run -- fly tenant create acme "Acme News"
```

```bash exec
cargo run -- fly user create alice --display-name Alice < password.txt
```

```bash exec
cargo run -- fly member add acme alice --role admin
```

开完户删掉 `password.txt`。三条命令在部署后照样运行（`./newsroom fly ..`），新库上先运行 `./newsroom migrate up` 或先启动一次服务，命令进程不自动迁移。用户忘记密码时在终端里运行 `./newsroom fly user password alice`，确认后输入新密码，她原有的会话随之失效；丢了验证器用 `./newsroom fly totp reset alice`，停用账户用 `./newsroom fly user disable alice`。

改角色对已是成员的账户执行，例如 `./newsroom fly user create bob < password.txt`、`./newsroom fly member add acme bob --role member` 之后 `./newsroom fly member update acme bob --role admin`（按上面登记了 `with_roles` 的接线；没有登记时加 `--manager-role admin`，写出管成员的角色）。改动会让租户里不再有管理员时什么都不改、以 1 退出：bob 升为 admin 之前，alice 是 acme 唯一的 admin，这时 `./newsroom fly member update acme alice --role member` 会被拒，有意清空时改写 `--allow-no-manager`。`./newsroom fly user list` 列出账户，`./newsroom fly member list acme` 列出租户成员与角色。

轮换 `app.key` 后、从 `app.previous_keys` 删掉旧 key 之前运行一次 `./newsroom fly totp rekey`，它输出 `unreadable 0` 后再删。密码提示读 stdin、写 stderr，不依赖控制终端；经 EC2 的 `kxed-command.sh` 执行时的表现没有在 systemd 主机上实测，见 [已知问题](KNOWN-ISSUES.md#deploy-runtime)。全部命令、脚本里的写法与报错见 [Fly 合同的账户运维命令](FLY.md#账户运维命令)。

文章迁移的 `down` 也在这里跑一遍：回滚最近执行的一条，看状态，再执行回去，最后用 `db seed` 写入演示文章。`migrate down` 与 `db seed` 都是破坏性命令，终端里运行时确认一次，脚本里带 `--force`：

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

预期输出，账户的五条仍是 `applied`：

```text output
MIGRATION                             STATUS
m20261011_000001_fly_account_tables   applied
m20261012_000001_fly_users_disabled   applied
m20261015_000001_fly_usernames        applied
m20261019_000001_fly_account_indexes  applied
m20261019_000002_fly_lookup_indexes   applied
m20261006_000001_create_articles      pending
```

```bash exec
cargo run -- migrate up
```

预期输出：

```text output
MIGRATION
m20261006_000001_create_articles
```

写入演示文章：

```bash exec
cargo run -- db seed --force
```

预期输出：

```text output
SEEDER
DemoSeeder
```

未登录时打开文章列表被拒绝；用 `alice` 登录后再打开同一个地址。`alice` 只属于租户 `acme`，登录完成就进入这个租户，不用再选。登录表单带 CSRF 字段，命令先取表单页里的 `csrf` 再提交，带 cookie 的写请求还要发同源 `Origin`，cookie 存在 `cookies.txt`：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/t/acme/articles
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/login | sed -n 's/.*name="csrf" type="hidden" value="\([^"]*\)".*/\1/p')
curl --silent --output /dev/null --write-out '%{http_code} %header{location}\n' --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode username=alice --data-urlencode password=newsroom-demo-password http://127.0.0.1:8080/account/login
curl --silent --cookie cookies.txt http://127.0.0.1:8080/t/acme/articles | grep -o 'Ship the admin panel' | head -n 1
```

预期输出，依次是未登录被拒、登录成功直接进入 `acme` 的文章列表、列表里的文章：

```text output
401
303 /t/acme/articles
Ship the admin panel
```

浏览器里未登录打开 Panel 地址时，认证层带着这个地址 302 到 `/account/login`，登录后回到原来要打开的文章列表；属于多个租户的账户没有原地址时停在账户页选租户。后台顶栏右侧是 Panel 缺省渲染的账户菜单，`main` 里不用写：用户菜单链到账户页与退出确认页；账户属于多个租户时左边另有租户切换器，选另一个租户打开 `/account/tenant?tenant=<id>&return_to=<当前页>` 的切换确认页，页面写出当前租户，点「Switch to <租户名>」后进入该租户的文章列表，点「Back to panel」回到刚才那一页；会话已过期时这几个页面先送去带同一个原页地址的登录页。在账户页改密成功后被退出，转到的登录页上方说明「Password changed. Sign in with your new password.」，只显示这一次。成员租户超过 20 个时，账户页的租户组在标题下、列表前给出搜索框，搜不到时组标题与「Clear search」仍在。要在顶栏多放一个入口写 `Panel::topbar_item(|ctx, topbar| ..)`，闭包的 `topbar.return_to()` 是本页地址；要换成自己的顶栏，先写 `Panel::without_account_menu()`，再在 `topbar_item` 里用 `topbar.account_menu(ctx)` 取缺省菜单的槽位组合。

起第二个进程时让它读到同一个 `database.url` 与同一个 `app.key`（同机同目录下配置文件已经一致，跨机器用 `KXED__DATABASE__URL` 指向共享库并设同一个 `KXED__APP__KEY`）；`SecurityPlugin` 的限流默认按进程计数，集群里每个进程都要设 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=rate_limit`（或按[扩容前后对照](SCALING.md#扩容前后对照)编入 `security-redis` feature、注册 `RedisPlugin`，设 `KXED__REDIS__URL` 并设 `KXED__SECURITY__RATE_LIMIT__BACKEND=redis` 共用计数，缺省的 `memory` 不随注册的 plugin 改变），否则启动失败。session 已由 `FlyAccountPlugin::seaorm` 存进共享库，`session.backend` 不改成 `redis`。再按[跑多进程](guide/10-cluster.md)配 Fabric 地址与 `expected_nodes`：在 A 上登录得到的 cookie 到 B 上同样有效，页面固定在 owner 进程，其他进程透明转发。可运行的多租户、多角色版本是 [fly-tenant](../examples/fly-tenant/README.md)，由 `cargo xtask fly-cluster` 用多个真实进程覆盖。

### 部署到反向代理之后

常见部署是进程绑 `127.0.0.1:8080`，同一台机器上的 Caddy 或 NGINX 终止 TLS 后转发过来。这时每个请求的连接对端都是代理的 `127.0.0.1`。如果仍按 `peer` 取来源，全站只有一个来源失败计数：任何人在限流窗口内连续输错密码，所有用户（包括密码正确的）都会被拒绝登录。Security 的按来源限流和 Livecell 转发准入的按来源限速也会塌成同一个桶。

在部署环境里把策略设成 `forwarded_headers`，不用改代码：部署清单写环境变量 `KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers`，或写进该环境的 `config/environments/<KXED_ENV>/security.toml`：

```toml
[trusted_proxy]
policy = "forwarded_headers"
```

不写 `cidrs` 时只信任一层代理，取 `X-Forwarded-For` 的最右一项，所以代理要用客户端真实地址覆盖它，并且 HTTP 端口只能经这个代理访问，否则客户端可以自己写转发头冒充别的来源。有多层代理（CDN 加负载均衡、ALB 加 NGINX），或 HTTP 端口还能被代理之外的地址访问时，在同一节写 `cidrs` 列出各层代理的网段：对端不在其中的请求按对端计，伪造的转发头不起作用。写法与跳过规则见 [客户端 IP](guide/15-tls-grpc.md#客户端-ip)。

登录失败的来源计数、Livecell 的转发准入和 handler 的 `ClientIp` 读的是 Security 还原出的同一个地址，Fly 与 Livecell 没有自己的代理配置，规则见 [Fly 合同的账户与会话](FLY.md#账户与会话)。没有注册 `SecurityPlugin`，或者注册了但没有设置 `security.trusted_proxy.policy` 时，来源只能取连接对端，`FlyAccountPlugin` 启动时会写一条 `category = "security"` 的 warn。

## 下一步

| 接下来要做的事 | 读这一份 |
|---|---|
| 登录态、可撤销 token、session 与 JWT 的边界，撤销合同 | [`AUTH.md`](AUTH.md) |
| Resource、Panel、账户 service 的完整合同 | [`FLY.md`](FLY.md) |
| 首页仪表盘：每块卡片各自取数，读取失败、无权与过期按卡片显示 | [`FLY.md` 的仪表盘](FLY.md#仪表盘) |
| 给运维的队列页与死信页：看积压、暂停与恢复队列、重放与清除死信 | [`FLY.md` 的队列页与死信页](FLY.md#队列页与死信页) |
| 顶栏跨 Resource 搜索：`Panel::with_global_search()` 加上 `ResourceContract::global_search` | [`FLY.md` 的全局搜索](FLY.md#全局搜索) |
| 顶栏铃铛与站内信抽屉：开 `notify` feature，`Panel::database_notifications(ready.notifications()..)` | [`FLY.md` 的通知中心](FLY.md#通知中心) |
| N>1 时页面归址、转发与重挂 | [`LIVECELL.md` 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| 字段、表格、动作与面板组件 | [`SDUI.md`](SDUI.md) |
| 不开浏览器给页面写测试：挂载组件、触发事件、断言渲染与跳转 | [`LIVECELL.md` 的组件测试驱动](LIVECELL.md#组件测试驱动)（`LiveTest`） |
| 自定义页面的布局、加载、空态、错误与权限拒绝的设计规范 | [`FLY-DESIGN.md`](FLY-DESIGN.md) |
| 多进程部署要核对的共享存储与代理设置 | [Livecell 多进程](../deploy/README.md#livecell-多进程) |
| 迁移命令、Seeder 与 `migrate fresh --seed` | [迁移与演示数据](guide/20-migrations.md) |
| 多租户、多角色的可运行后台，由真实多进程覆盖 | [fly-tenant 示例](../examples/fly-tenant/README.md) |
| Livecell 多进程下的页面转发、跨进程推送与共享上传 | [livecell-cluster 示例](../examples/livecell-cluster/README.md) |
