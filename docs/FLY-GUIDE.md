# Fly CRUD 教程

本教程从空目录做出一个文章后台 `newsroom`：列表、新建、详情、编辑和侧栏导航，再接上登录、租户与 session。第 1 到第 6 节的数据放在进程内存里，第 7 节换成 SQLite，并加入账户、租户与 session 存储。它使用独立 Fly 应用层，字段与布局由 SDUI 提供。完整行为见 [Fly 合同](FLY.md)。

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
edition = "2021"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["livecell-fly"] }
```

依赖写法照抄 [README 快速开始](../README.md#快速开始)。本教程只用 SQLite，不需要补丁表；换成 PostgreSQL 或 MySQL 的 feature 时加上 [依赖补丁](../README.md#依赖补丁)的补丁表。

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

/* 应用自有的语义 class，只在本工程的页面里使用。 */
.newsroom-hint {
  margin: 0;
  color: var(--kxed-muted);
  font-size: 0.875rem;
}
```

`tokens.css` 在 `:root` 由基础色派生出语义色。自定义属性里的 `var()` 在声明它的元素上求值后再继承，`--kxed-ring` 与 `--kxed-focus-outline` 在 `:root` 已经算成蓝色，只改 `--kxed-primary` 时 hover、light 底与焦点环仍是原来的蓝色，因此换主色要在同一作用域把上面这组变量连同焦点环一起重新声明。按钮的 `--kxed-role-*` 声明在 `.kxed-color-primary` 元素上，会读到这里的新值。色阶、阴影与圆角的取值见 [Livecell 主题 token](LIVECELL.md#主题-token)。

样式使用普通 CSS 文件与语义 class。不使用 Tailwind CSS、utility CSS framework 或 PostCSS。

## 3. 文章、首页与入口

代码分成四个文件：`store.rs` 存取文章，`articles.rs` 把文章声明成 Fly Resource，`home.rs` 是首页，`main.rs` 组装 Panel 与 App。第 7 节换存储时只重写 `store.rs` 与 `main.rs`，Resource 不变。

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

`ResourceContract` 是 Resource 的显式契约：表单、表格、权限和四个数据操作都由应用写出，框架不从模型推断。`access` 先确认 viewer 属于某个租户，带 id 时再确认这一行在该租户里；其余方法都只操作这个租户的数据。

新建 `src/articles.rs`：

```rust
use crate::store::{Article, Store};
use kxed::plugins::livecell::fly::{ResourceAccess, ResourceContract, ResourceError, ResourceFuture};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, MemoryRecords, RecordError, RecordSource, Rule, Schema, Select,
    SelectOption, Table, TableQuery, TableState, TextColumn, TextInput, Textarea, Viewer,
};
use kxed::serde_json::Value;
use std::sync::Arc;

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

    fn record_label(record: &Value) -> String {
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

    fn access<'a>(&'a self, viewer: &'a Viewer, id: Option<&'a i64>) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async move {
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
        })
    }

    /// 每次取数都读一次当前数据，写操作之后的查询立刻反映新数据。
    fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource> {
        let articles = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let articles = articles.clone();
            let viewer = viewer.clone();
            async move {
                let tenant = articles.tenant(&viewer).await?;
                let rows = articles.store.list(&tenant).await?;
                MemoryRecords::new(rows)
                    .searchable(["title", "body"])
                    .load(&query)
                    .await
                    .map_err(RecordError::from)
            }
        })
    }

    fn find<'a>(&'a self, viewer: &'a Viewer, id: &'a i64) -> ResourceFuture<'a, Value> {
        Box::pin(async move {
            let tenant = self.tenant(viewer).await?;
            self.store.find(&tenant, *id).await?.ok_or_else(not_found)
        })
    }

    fn create<'a>(&'a self, viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, i64> {
        Box::pin(async move {
            let tenant = self.tenant(viewer).await?;
            self.store.create(&tenant, article(data)).await
        })
    }

    fn update<'a>(&'a self, viewer: &'a Viewer, id: &'a i64, data: &'a Value) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            let tenant = self.tenant(viewer).await?;
            match self.store.update(&tenant, *id, article(data)).await? {
                true => Ok(()),
                false => Err(not_found()),
            }
        })
    }

    fn delete<'a>(&'a self, viewer: &'a Viewer, id: &'a i64) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            let tenant = self.tenant(viewer).await?;
            match self.store.delete(&tenant, *id).await? {
                true => Ok(()),
                false => Err(not_found()),
            }
        })
    }
}
```

`MemoryRecords` 在内存里完成搜索、排序与分页，适合一个租户的数据量能整页读回的场景；数据量大时 `records` 改用 SeaORM 数据服务 `SeaOrmStore`，见 [Fly 合同](FLY.md)。

新建 `src/home.rs`：

```rust
use kxed::plugins::livecell::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LiveError, RenderContext,
};

pub(crate) struct Home;

impl LiveComponent for Home {
    fn title(&self) -> Option<String> {
        Some("Newsroom".to_string())
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(LiveError::not_found(format!("unknown event {}", event.target))) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Newsroom")))
            .child(
                HtmlP::new()
                    .class("newsroom-hint")
                    .child(Html::text("Pick Articles in the sidebar.")),
            )
            .to_html()
    }
}
```

`src/main.rs` 的完整内容是：

```rust
mod articles;
mod home;
mod store;

use kxed::plugins::livecell::fly::{Panel, PanelAccess, PanelFuture};
use kxed::plugins::livecell::sdui::{Brand, Viewer};
use kxed::plugins::livecell::{style, Layout, LivecellPlugin};
use kxed::prelude::*;
use std::sync::Arc;

struct PublicDemoAccess;

impl PanelAccess for PublicDemoAccess {
    fn allows<'a>(&'a self, _panel: &'a str, _viewer: &'a Viewer, _path: &'a str) -> PanelFuture<'a, bool> {
        // 此示例只有公开的临时文章；生产应用必须查询真实权限，见第 7 节。
        Box::pin(async { Ok(true) })
    }
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let articles = articles::Articles::new(store::Store::seed());
    let plugin = LivecellPlugin::new()
        .layout(Layout::new().styles([style!(file: "assets/app.css")]));
    Panel::new("newsroom", "/", Arc::new(PublicDemoAccess))
        .brand(Brand::make("Newsroom").url("/"))
        .page("/", "Dashboard", || home::Home)
        .resource(move || articles.clone())
        .register(&plugin.runtime())?;
    App::new()
        .runtime_config(App::exit_on_config_error(RuntimeConfig::load())?)
        .plugin(plugin)
        .run()
        .await
}
```

`Panel` 统一注册页面、生成导航、检查入口权限并转发内层组件的完整生命周期。应用不需要编写包装组件。`register` 失败必须终止启动，不能使用部分注册的路由。`PublicDemoAccess` 只适合本节的公开临时数据，第 7 节换成按账户与租户判定的 `FlyAccounts`。

`RuntimeConfig::load()` 读取工作目录下的 `config/` 与 `KXED__*` 环境变量，零配置时 HTTP 监听 `127.0.0.1:8080`。`run()` 在启动前按 `RUST_LOG`（默认 `info`）安装日志，plugin 失败的细节与运行期 warn 都写在 stdout，见 [上手教程附录](GUIDE.md#附录进程的缺省行为)。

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
- 内容区：`Newsroom` 标题与一行说明。

点侧栏的 `Articles`：地址变成 `/articles`，页面不整页刷新，只有内容区被 morph 成文章列表。列表里有 `Title`、`Status`、`Body` 三列，`Title` 与 `Status` 表头可排序，工具条上有搜索框，每行末尾一个删除按钮，页头右侧是 `New Article` 主按钮。

在搜索框里输入：搜索词写进地址栏的 query，刷新与浏览器回退都停在同一份结果上。表格状态不从进程内存恢复，换进程重挂后仍是同一页。

点某一行：进入 `/articles/{id}/edit`，顶栏面包屑是 `Articles / Edit <标题>`，点 `Articles` 回到列表。表单单列限宽，底部依次是 `Save` 主按钮与 `Cancel`。改完 `Save` 落到 `update()`，弹出通知 `Article saved`。标题清空再保存会被 `validator()` 拦下，字段下方出现错误文案，`update()` 不会被调用。详情地址 `/articles/{id}` 使用 `infolist()` 在带边框的纸面上平铺 `Title`、`Status`、`Body` 三个只读字段，页头右侧是 `Edit` 主按钮。

点 `New Article` 进 `/articles/create`，填标题后 `Create` 落到 `create()`，通知 `Article created`，随后跳回列表页。行末的删除按钮先在旁边弹出 `Delete this Article?` 确认，焦点落在 `Cancel` 上，点 `Delete` 才落到 `delete()`。

还没有文章时，列表位置显示 `No Articles yet` 空态和 `New Article` 入口；搜索没有结果时表格保留，空行提示 `No matching Articles` 并给出 `Clear filters`。打开不存在的 `/articles/999` 得到 404 结果页和 `Back to Articles`，无权访问得到 403 结果页，service 读取失败得到带 `Try again` 的错误结果页。

按钮、页头、通知与校验文案由 Fly 与 SDUI 的内置目录给出，有 `en` 与 `zh-CN` 两种语言。默认只协商 `en`；要按浏览器语言显示中文时做两步：注册 Panel 之前把 `panel.build_catalog()?` 交给 `LivecellPlugin::new().catalog(..)`，再在 `config/livecell.toml` 的 `[i18n]` 写 `supported = ["en", "zh-CN"]`（要让中文作默认时再写 `default_locale = "zh-CN"`）。语言清单只写在配置里，`supported` 里有目录缺的语言时启动失败。完整接线见 [fly-tenant](../examples/fly-tenant/README.md) 与 [Fly 合同](FLY.md#界面语言)。

## 5. 四个页面各自要什么

`routes()` 默认把 `plural_label()` 规整成路径，`Articles` 得到 `ResourceRoutes::new("/articles")`；地址要固定或嵌在父记录下时自己实现 `routes()`。四条路由由它派生：`index_pattern()`、`create_pattern()`、`view_pattern()` 与 `edit_pattern()` 各给一条，`patterns()` 按注册顺序一次给全四条。每个页面骨架只调用契约里它需要的那几个方法，缺哪个就补哪个。

| 页面 | 路由 pattern | 调用的契约方法 |
|---|---|---|
| `ListPage` | `/articles` | `access`（`None` 检查列表与新建，当前页每行再按 `Some(id)` 检查）、`table`、`table_defaults`、`tree_parent`、`records`、`key_field`、`plural_label`、`label`、`delete`、`actions`、`authorize_action`、`run_action` |
| `CreatePage` | `/articles/create` | `access`（`None`）、`form`、`blank_form`、`mount_form`、`validator`、`dehydrator`、`create`、`label`、`plural_label`、`actions`、`authorize_action`、`run_action` |
| `ViewPage` | `/articles/{id}` | `access`（`Some(id)`）、`find`、`record_value`、`infolist`、`record_label`、`label`、`plural_label`、`delete`（仅 `deletable()` 时）、`actions`、`authorize_action`、`run_action` |
| `EditPage` | `/articles/{id}/edit` | `access`（`Some(id)`）、`find`、`record_value`、`mount_form`、`form`、`validator`、`dehydrator`、`update`、`delete`、`record_label`、`label`、`plural_label`、`actions`、`authorize_action`、`run_action` |

表里的方法按有没有默认实现分两组。

没有默认实现、每个 Resource 都必须写的：`label`、`form`、`access`、`records`、`find`、`create`、`update`、`delete`，以及 `Record`（要实现 `Serialize`）与 `Id` 两个关联类型。

有默认实现的：

| 方法 | 默认行为 |
| --- | --- |
| `routes` | 由 `plural_label` 规整成路径 |
| `plural_label`、`record_label` | 同 `label` |
| `key_field` | `"id"` |
| `table` | `Table::from_schema`：`form()` 的每个顶层字段一列文本，敏感字段不成列 |
| `record_value` | 记录序列化后只取 `key_field` 与 `form()` 的顶层字段，其他列不进 store |
| `table_defaults` | `TableQuery::new()` |
| `tree_parent` | `None`，不渲染成树形表格 |
| `infolist` | `form()` 的每个顶层字段一条文本 entry，敏感字段不展示 |
| `validator`、`dehydrator` | 从 `form()` 派生：服务端执行字段规则，disabled、不可见字段与表单外的键不进提交面 |
| `record_id` | `record_value` 里 `key_field` 的文本按 `FromStr` 解析 |
| `blank_form` | 空对象 |
| `mount_form` | 原样返回初始值 |
| `actions` | 空列表 |
| `authorize_action` | 一律返回 `false` |
| `run_action` | 一律返回 `Denied` |

本教程的列表要排序、搜索与徽标，因此自己实现 `table`；`store.rs` 的行里带着 `tenant`，默认的 `record_value` 只取 `id` 与表单字段，租户列不会进入浏览器可见的 store。详情页要展示表单外的字段（例如创建人）时，同时实现 `record_value` 与 `infolist`。

几个方法的调用方式与页面骨架的名字不完全对应：

- `access` 每次 mount、event 与列表取数都会重新调用。`ListPage` 先用 `None` 检查列表权限，取回当前页后再对每一行用 `Some(id)` 调一次，行链接、行内删除与行动作按这一份结果显示；`CreatePage` 用 `None` 检查新建权限；`ViewPage` 与 `EditPage` 用 `Some(id)` 分别检查查看与修改权限，页头的编辑、删除入口再读同一份结果里的 `Update`、`Delete`。默认没有权限，`access` 是必须自己写的方法。
- `actions` 声明的动作在四个页面都会被装进页头或行操作，`authorize_action` 在生成可见性和执行前各检查一次，`run_action` 执行。`actions()` 留空时这三个方法都不会被调用；声明了动作却不实现 `authorize_action`，动作会被全部隐藏。
- `delete` 同时被 `ListPage` 的行内删除、`EditPage` 的页头删除与 `ViewPage` 的页头删除（需要 `ViewPage::deletable()`）调用；`CreatePage` 不删除。
- `table_defaults` 与 `tree_parent` 只有 `ListPage` 读取：前者给初始分页、排序与筛选，后者返回父字段名时列表按 parent_id 渲染成树形表格。关联页面里的列表同样采用它们。
- `records` 不是由页面直接调用，而是经 `ListPage` 内部的数据源包装：`load`、`children` 与展开行的 `detail` 每次都用当前 viewer 重新取一次数据源。
- `record_id` 在四个页面骨架里都不被读取，创建后的跳转直接用 `create` 返回的 `Id`。

`Panel::resource` 注册全部四页。需要自定义页面组合时可以使用 `Panel::page` 与 `Panel::hidden_page` 分别注册导航入口和隐藏页面。独立使用 `ListPage` 时，`record_target` 控制整行链接：`RecordTarget::View` 去详情页，`RecordTarget::Edit`（默认值）去编辑页，`RecordTarget::None` 不添加链接。链接所指向的页面必须同时注册。

页头上的动作同样可以摘掉：`ListPage::without_row_delete()` 去掉行内删除，`ViewPage::without_edit()` 去掉详情页的编辑入口，`EditPage::without_delete()` 去掉编辑页的删除动作。`ViewPage` 默认只读，要在详情页删除得显式调用 `ViewPage::deletable()`。

`validator()` 与 `dehydrator()` 默认从 `form()` 派生。保存时服务端把表单按当前取值渲染一遍，取回其中的全部字段，非当前页签、向导非当前步、折叠面板与 Repeater 条目里的字段都在内：字段声明的 `Rule` 与 `required` 在服务端执行，不可见容器里的字段不校验；提交面从空对象开始，只写入留在提交面上的字段，disabled 字段、不可见字段与浏览器写入的表单外键（例如 `role`）都不会进 `create` 与 `update`。`.child(Html)` 里预先渲染好的字段不经过这次渲染，不在派生范围内。

要增减字段时手写这两个方法，写法是 `Validator::from_schema(Self::form()).field(&extra).without("name")`，`Dehydrator` 同理：`field` 追加字段或替换同名字段的声明，`without` 去掉一个字段及其子字段。

表单规则之外的服务端二次校验（唯一性以外的业务约束、跨字段关系）在 service 里做，失败时返回 `ResourceError::invalid(message).on_field(name)`。页面发出 warning 通知，文案同时落在该字段下方，表单与输入保留；不标字段时只发通知。唯一约束冲突仍用 `ResourceError::conflict`。

## 6. 生命周期与部署

`render` 是同步的，取数只能在 `mount`、event 与只读 `query` 中做。导航可见树、表格记录与详情数据必须提前准备好。Fly Panel 在挂载和事件处理中准备导航，并在进入内层组件前重新检查权限。直接使用 SDUI 的应用可以组合 `Navigation` 与 `PanelLayout`，自行定义页面和授权流程。

`MountReason::Initial` 表示业务首次进入。`Navigate` 是 SPA 换页，`Remount` 是换进程重建，两者都会再执行 `mount`。在 `ResourceContract::mount_form(viewer, reason, form)` 中，首次进入的副作用应只在 `reason == MountReason::Initial` 时执行。该条件不能保证业务操作全局唯一；重挂期间旧 page 与新 page 可能同时存活，service 仍需通过持久幂等键或条件写防止重复副作用。需要串行实体状态时使用 Resident，并遵守其存储 fence 合同。

N>1 部署下 `UploadHandler` 必须写全集群可读的共享存储。page 状态在持有它的进程内存里，上传票据却可能由任意接入节点发起，写进程本地目录会静默成功而另一个节点读不到。S3 兼容对象存储可以直接用 facade feature `livecell-object-store` 的 `ObjectStoreUploads`，共享卷或其他集中存储也可以，本地相对路径不行；文件字段的 token 由浏览器写回，要按 [租户权限与数据条件](FLY.md#租户权限与数据条件) 挂 `verify_token`；`livecell.assets.local_dir` 指向的本地覆盖目录内容同样必须全集群一致，否则同一个资产 URL 会在不同进程返回不同内容。可运行样例是 [livecell-cluster](../examples/livecell-cluster/README.md)，部署时要逐项核对的清单见 [Livecell 多进程](../deploy/README.md#livecell-多进程)。

组件树不执行 SQL。`RecordSource::load(&TableQuery)` 提供表格数据；`ResourceContract` 的 `find`、`create`、`update`、`delete` 调用应用 service。框架不从模型元数据推断表单与表格。带审计列的实体用 SeaORM 数据服务 `SeaOrmStore` 时必须启用审计，删除变为软删除，见 [审计与软删除](FLY.md#审计与软删除)。

Fly 在每次页面加载、事件和列表查询时检查 `access`。`records(viewer)` 与四个数据操作接收可信 `Viewer`，service 必须在每条查询、总数统计与写入中包含租户条件。

## 7. 登录、账户与租户

前面的 `PublicDemoAccess` 让任何人都能进 Panel。真实后台要先登录、按租户隔离数据，再按角色决定能做什么。Fly 把这件事拆给四个部件：

| 部件 | 负责 |
|---|---|
| `AccountService`（参考实现 `SeaOrmAccountService`） | 账户表、密码哈希、登录限流、TOTP、成员资格与安全戳的持久化 |
| `FlyAccounts` | 把 `AccountService` 接成 Auth 的账户 validator 与 Panel 的 `PanelAccess`，每次授权都重新读取成员角色 |
| `AuthPlugin::with_sessions()` 加 `SessionPlugin` | 可撤销的认证记录与 cookie 存储，登录后的 session 由它们保存 |
| `FlyAccountPlugin` | 注册登录、二次验证、账户与租户切换路由 |

认证只有用户名、密码与可选 TOTP，没有邮件，因此不提供密码重置、邮箱验证与邮件 MFA。

本节把账户、认证记录、session 与文章放进同一个 SQLite 文件，Panel 挂到 `/t/{tenant}` 下，租户只取自登录 session，URL 里的租户段要与它一致。

### 依赖与配置

`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.1.0"
edition = "2021"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["livecell-fly-seaorm", "auth-sqlite", "seaorm-sqlite", "seaorm-migration", "security", "session-sqlite"] }
```

| feature | 提供 |
|---|---|
| `livecell-fly-seaorm` | `SeaOrmAccountService`，账户、租户与成员表 |
| `auth-sqlite` | `SqlAuthStore`，可撤销认证记录存进 SQLite |
| `session-sqlite` | `SqlSessionStore`，cookie session 存进同一个库 |
| `seaorm-sqlite`、`seaorm-migration` | SeaORM 的 SQLite 驱动、`DatabaseConfig::connect` 与迁移框架 |
| `security` | `SecurityPlugin`：CSRF、WebSocket Origin、安全响应头、按来源限流，以及登录来源采信哪个地址 |

本教程的限流按进程计数，不需要 Redis。多进程部署要让各进程共用限流计数时另加 `security-redis`，它隐含 `redis` 并提供 `RedisPlugin`，接线见[接线](#接线)一节。

`auth.default_policy` 默认是 `required`，未声明的路径都要求登录。账户前缀只写在 `FlyAccounts::new` 里一次：`FlyAccountPlugin` 在 build 期把它挂载的账户路由（登录、二次验证、账户页与各账户动作）按精确路径登记为匿名路径，这些路由自己校验会话，不用再写进 `auth.anonymous_paths`。前缀和账户路由的子路径都没有放开，应用挂在 `/account` 下的其他路由（包括 `/account/profile/export` 这类账户路由之下的路径）仍要求登录；`home` 不能落在账户前缀之下，`FlyAccounts::new` 会拒绝。`auth.required_paths` 覆盖了某个账户路由时，`KXED_CONFIG_CHECK=1` 预检（注册了实例时）与启动都失败；同时注册 `AuthorizationPlugin` 时，账户路由还要写进 `authorization.public_paths`，缺了同样失败，报错列出缺的路径。

登录失败按账户和来源分别计数，来源是哪个地址由 `security.trusted_proxy.policy` 决定，账户路由默认跟随它（`fly.accounts.trusted_proxy = "inherit"`）。`peer` 取连接对端，适合客户端直连本进程；进程前面有同机反向代理时要改成 `forwarded_headers`，见本节末尾的[部署到反向代理之后](#部署到反向代理之后)。`security.body_limit_bytes`、`server.http.max_body_bytes` 与 Livecell 上传上限的默认值都是 2 MiB，本教程不用改；调大上传上限时同时调大另外两项，否则 `LivecellPlugin` 拒绝启动。上传上限是 `LivecellPlugin` 实例的构造参数，`KXED_CONFIG_CHECK=1` 预检只在注册了实例时同样以 78 退出；本教程的 `LivecellPlugin` 在 `plugins_with` 的闭包里构造（见[接线](#接线)），预检没有实例，这一项由 `LivecellPlugin` 的 build 判定。

新建 `config/security.toml`：

```toml
[trusted_proxy]
policy = "peer"
```

`database.url` 没有默认值，下面的启动命令用环境变量给出绝对路径，这里只写连接池与 WAL。

新建 `config/database.toml`：

```toml
max_connections = 8
sqlite_journal_mode = "wal"
```

应用自己有两项配置：`totp_key` 是加密 TOTP 密钥用的 32 字节密钥（64 个十六进制字符），全部进程用同一把，同一个数据库要一直用同一个值，否则已保存的 TOTP 密钥解不开，生成方式见 [密钥生成](../deploy/README.md#密钥生成)；`seed_password` 是演示账户 `alice` 的初始密码。两项都没有默认值，缺失时读取 section 失败，进程不启动，报错不回显取值。

新建 `src/config.rs`：

```rust
use kxed::plugins::livecell::fly::seaorm::account::{TotpKey, MIN_PASSWORD_CHARS};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::{ConfigError, SecretString};

#[derive(Deserialize)]
pub(crate) struct NewsroomConfig {
    pub(crate) totp_key: SecretString,
    pub(crate) seed_password: SecretString,
}

impl ConfigSection for NewsroomConfig {
    const NAMESPACE: &'static str = "newsroom";

    fn defaults() -> Value {
        json!({ "totp_key": "", "seed_password": "" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if TotpKey::from_hex(self.totp_key.expose_secret()).is_err() {
            return Err(error("totp_key must be 64 hexadecimal characters shared by every process"));
        }
        if self.seed_password.expose_secret().chars().count() < MIN_PASSWORD_CHARS {
            return Err(error(format!("seed_password must be at least {MIN_PASSWORD_CHARS} characters")));
        }
        Ok(())
    }
}

kxed::config_section!(NewsroomConfig);

impl NewsroomConfig {
    pub(crate) fn totp_key(&self) -> TotpKey {
        TotpKey::from_hex(self.totp_key.expose_secret()).expect("validated when the section was read")
    }
}

fn error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: NewsroomConfig::NAMESPACE,
        message: message.into(),
    }
}
```

### 表与迁移

账户表由 `SeaOrmAccountService::migrate` 建出，文章这类业务表用 SeaORM 的迁移框架管理。facade feature `seaorm-migration` 再导出 `kxed::plugins::seaorm::sea_orm_migration`，常用的是 `MigratorTrait`、`MigrationTrait`、`MigrationName` 与 `SchemaManager`。每个迁移有一个唯一名字，`up` 里用 `SchemaManager` 建表；`Migrator::up(&db_or_txn, None)` 在启动时执行，已执行的迁移记在 `seaql_migrations` 表里，重复启动不重做。

kxed 的教程与示例只用这一种写法管理业务表：`Migrator` 列出迁移，在一个事务里执行，事务先取得全局唯一的迁移锁；有账户表时 `SeaOrmAccountService::migrate` 放进同一个事务。[上手教程第 10 节](GUIDE.md#10-search全文检索) 在 Plugin 的 `start` 里用 `SeaOrmPlugin` 的连接池执行，本节在 `main` 里、`App` 之前用自建连接池执行，迁移清单与取锁方式相同。框架没有统一的迁移入口，也不替应用的 `Migrator` 取锁。

多个进程同时启动时迁移要串行：

| 数据库 | 串行化方式 |
|---|---|
| SQLite 文件库 | 迁移放进 `SqliteTransactionMode::Immediate` 事务，第一个进程持有写锁完成迁移，其余进程排队后看到迁移已记录 |
| PostgreSQL | 在迁移事务里先执行 `SELECT pg_advisory_xact_lock(<应用自选的 64 位常量>)`，锁随事务提交或回滚释放；PostgreSQL 的 DDL 参与事务，迁移失败整体回滚 |
| MySQL、TiDB | `GET_LOCK` 是连接级锁，经连接池直接执行时取锁与迁移可能落在不同连接上，所以要在同一个 `DatabaseTransaction` 上取锁、迁移、`RELEASE_LOCK`；DDL 会隐式提交，锁只保证串行，不保证迁移原子，迁移要写成失败后可以重跑 |
| 不想在启动路径上迁移 | 部署前用同一个 binary 跑一次性迁移任务，应用进程启动时不再迁移 |

`SqlAuthStore::migrate` 与 `SqlSessionStore::migrate` 只接受连接池，不能放进上面的事务；它们只建 `IF NOT EXISTS` 的表，在 PostgreSQL 上自己取 advisory lock，可以在多个进程里同时调用，写在迁移事务提交之后。

按数据库取锁的写法如下，`M` 是应用的 `Migrator`，锁名与常量由应用自选，全集群一致：

```rust
use kxed::plugins::seaorm::sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, SqliteTransactionMode, Statement,
    TransactionOptions, TransactionTrait,
};
use kxed::plugins::seaorm::sea_orm_migration::MigratorTrait;

const MIGRATION_LOCK: &str = "newsroom.migrations";

pub(crate) async fn migrate_serialized<M: MigratorTrait>(db: &DatabaseConnection) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let options = TransactionOptions {
        sqlite_transaction_mode: (backend == DatabaseBackend::Sqlite).then_some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let schema = db.begin_with_options(options).await?;
    match backend {
        DatabaseBackend::Postgres => {
            schema.execute_unprepared("SELECT pg_advisory_xact_lock(7302378917745113953)").await?;
            M::up(&schema, None).await?;
        }
        DatabaseBackend::MySql => {
            let lock = |sql: &str| {
                Statement::from_sql_and_values(DatabaseBackend::MySql, sql, [MIGRATION_LOCK.into()])
            };
            let locked = schema
                .query_one_raw(lock("SELECT CAST(COALESCE(GET_LOCK(?, 60), 0) AS SIGNED) AS locked"))
                .await?
                .map(|row| row.try_get::<i64>("", "locked"))
                .transpose()?;
            if locked != Some(1) {
                return Err(DbErr::Custom("migration lock was not acquired within 60s".to_owned()));
            }
            let migrated = M::up(&schema, None).await;
            schema.query_one_raw(lock("SELECT RELEASE_LOCK(?)")).await?;
            migrated?;
        }
        _ => M::up(&schema, None).await?,
    }
    schema.commit().await
}
```

`SeaOrmAccountService::migrate` 接受任何连接，放进同一个事务时在 `M::up` 之前调用。下文的 `db.rs` 只面向 SQLite，所以直接写 `Immediate` 事务。

迁移在注册 plugin 之前执行，所以要先有连接池。`DatabaseConfig::connect()` 按 `database` 配置建池，与 `SeaOrmPlugin` 用同一套参数，并在 `database.startup_timeout` 内重试多进程同时首次切 WAL 时的 SQLite BUSY 与 LOCKED。

`KXED_CONFIG_CHECK=1` 的配置预检只覆盖 `run()` 内 kxed 自身的配置校验，`run()` 之前执行的代码照常执行。所以连库、迁移与 seed 不写在 `run()` 之前：下文的 `main` 先由 `load_config` 读 `database` 与 `newsroom` 两段配置，再把连库和要连库才能构造的 plugin 放进 `App::plugins_with` 的闭包；预检不执行闭包，按闭包返回的 plugin 类型认领它们的 section，正式启动才执行它。`load_config` 的结果交给 `App::exit_on_config_error`：预检模式下读配置出错时，它打印 `config check: FAIL` 报告并以 78 退出，与 `run()` 内的预检一致，只是报告只有这一条错误；直接用 `?` 时进程以 1 退出且没有报告。`NewsroomConfig` 用 `kxed::config_section!` 登记，`newsroom` 段的取值错误因此在 `load_config` 里报出，预检规则见 [上手教程第 7 节](GUIDE.md#7-配置)。

新建 `src/db.rs`：

```rust
use crate::store::entity as article;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::seaorm::sea_orm::{
    DatabaseConnection, DbErr, Schema, SqliteTransactionMode, TransactionOptions, TransactionTrait,
};
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;
use kxed::plugins::seaorm::DatabaseConfig;

/// 建表放进 IMMEDIATE 事务：`IF NOT EXISTS` 与迁移记录都是先读后写，
/// 延迟事务升级写锁时 SQLite 直接返回 BUSY 而不排队。
pub(crate) async fn open(config: &DatabaseConfig) -> Result<DatabaseConnection, DbErr> {
    let db = config.connect().await?;
    let immediate = TransactionOptions {
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..TransactionOptions::default()
    };
    let schema = db.begin_with_options(immediate).await?;
    SeaOrmAccountService::migrate(&schema).await?;
    Migrator::up(&schema, None).await?;
    schema.commit().await?;
    Ok(db)
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateArticles)]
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
}
```

### 按租户存取

`store.rs` 换成 SQLite 版本，方法签名不变，`articles.rs` 不用改。`tenant` 只信登录 session 里的用户与租户，再到成员表里确认这个用户仍属于该租户，被移出租户的用户下一次请求就看不到数据。每条查询、更新与删除都带 `tenant_id` 条件，别的租户的 id 与不存在的 id 一样返回「没有这一行」。

`src/store.rs` 的完整内容是：

```rust
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::livecell::sdui::Viewer;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait,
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
    accounts: Arc<SeaOrmAccountService>,
}

/// 数据库错误文本可能含表名与连接信息，只写日志，页面显示固定文案。
fn failed(error: DbErr) -> ResourceError {
    kxed::tracing::warn!(%error, "articles query failed");
    ResourceError::failed("Articles are temporarily unavailable")
}

fn row(model: Model) -> Value {
    json!({ "id": model.id, "title": model.title, "status": model.status, "body": model.body })
}

impl Store {
    pub(crate) fn new(db: DatabaseConnection, accounts: Arc<SeaOrmAccountService>) -> Self {
        Self { db, accounts }
    }

    pub(crate) async fn tenant(&self, viewer: &Viewer) -> Result<Option<String>, ResourceError> {
        let (Some(user), Some(tenant)) = (
            viewer.subject().and_then(|subject| subject.parse::<i64>().ok()),
            viewer.tenant(),
        ) else {
            return Ok(None);
        };
        let role = self.accounts.role(user, tenant).await.map_err(|error| {
            kxed::tracing::warn!(%error, "articles membership lookup failed");
            ResourceError::failed("Articles are temporarily unavailable")
        })?;
        Ok(role.map(|_| tenant.to_owned()))
    }

    pub(crate) async fn list(&self, tenant: &str) -> Result<Vec<Value>, ResourceError> {
        let models = Entity::find()
            .filter(Column::TenantId.eq(tenant))
            .order_by_asc(Column::Id)
            .all(&self.db)
            .await
            .map_err(failed)?;
        Ok(models.into_iter().map(row).collect())
    }

    pub(crate) async fn find(&self, tenant: &str, id: i64) -> Result<Option<Value>, ResourceError> {
        let model = Entity::find_by_id(id)
            .filter(Column::TenantId.eq(tenant))
            .one(&self.db)
            .await
            .map_err(failed)?;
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
        .await
        .map_err(failed)?;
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
            .await
            .map_err(failed)?;
        Ok(result.rows_affected > 0)
    }

    pub(crate) async fn delete(&self, tenant: &str, id: i64) -> Result<bool, ResourceError> {
        let result = Entity::delete_many()
            .filter(Column::Id.eq(id))
            .filter(Column::TenantId.eq(tenant))
            .exec(&self.db)
            .await
            .map_err(failed)?;
        Ok(result.rows_affected > 0)
    }
}
```

演示数据是一个租户 `acme`、它的管理员 `alice` 与三篇文章。重复启动不重复创建：已存在的账户不重新哈希密码，也不覆盖运行期改过的安全戳与 TOTP 状态。

新建 `src/seed.rs`：

```rust
use crate::store::{Article, Store};
use kxed::plugins::livecell::fly::account::AccountError;
use kxed::plugins::livecell::fly::seaorm::account::NewAccount;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;

pub(crate) const TENANT: &str = "acme";

pub(crate) async fn seed(accounts: &SeaOrmAccountService, store: &Store, password: &str) -> kxed::Result<()> {
    accounts.create_tenant(TENANT, "Acme News").await?;
    let alice = match accounts.find_user("alice").await? {
        Some(id) => id,
        None => match accounts
            .create_user(NewAccount { username: "alice", display_name: "Alice", password })
            .await
        {
            Ok(id) => id,
            // 另一个进程同时创建了同名账户，用它的。
            Err(AccountError::Conflict) => accounts.find_user("alice").await?.ok_or("seed account vanished")?,
            Err(error) => return Err(error.into()),
        },
    };
    accounts.add_member(alice, TENANT, "admin").await?;
    if store.list(TENANT).await?.is_empty() {
        for (title, status, body) in [
            ("Ship the admin panel", "published", "Panel skeleton, navigation and one resource."),
            ("Draft the release notes", "draft", "Collect the changes worth announcing."),
            ("Interview the on-call team", "draft", "Ask what breaks most often."),
        ] {
            let article = Article {
                title: title.to_owned(),
                status: status.to_owned(),
                body: body.to_owned(),
            };
            store.create(TENANT, article).await?;
        }
    }
    Ok(())
}
```

### 接线

`Panel` 用 `FlyAccounts` 代替 `PublicDemoAccess`，挂到 `/t/{tenant}` 下；`FlyAccounts::new` 的第二个参数是选好租户后进入的页面。认证记录存进 `SqlAuthStore`，session 存进 `SqlSessionStore`，两张表与账户表在同一个库里，多个进程打开同一个库就共享登录态。N>1 时进程内的 store 会让登录态按进程分裂，所以集群里没有在 `fabric.allow_process_local` 列出 `session` 时，进程内 session store 让启动失败。`SecurityPlugin` 的限流计数同理：多进程部署要共用一个计数时，`Cargo.toml` 的 features 加上 `security-redis`（它隐含 `redis`，编入 `RedisPlugin` 与限流的 Redis 后端），在 `App` 上注册 `RedisPlugin` 并设 `redis.url`；不共用时在 `fabric.allow_process_local` 列出 `rate_limit` 承认按进程计数。只加 `redis` feature 不够：限流没有编入 Redis 后端，`auto` 仍选进程内计数。

`src/main.rs` 的完整内容是：

```rust
mod articles;
mod config;
mod db;
mod home;
mod seed;
mod store;

use config::NewsroomConfig;
use kxed::audit::ActorIdKind;
use kxed::plugins::auth::{AuthPlugin, SqlAuthStore};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{style, FlyAccountPlugin, FlyAccounts, Layout, LivecellPlugin};
use kxed::plugins::seaorm::DatabaseConfig;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{SessionPlugin, SqlSessionStore};
use kxed::prelude::*;
use std::sync::Arc;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let (database_config, newsroom, runtime) = App::exit_on_config_error(load_config())?;
    App::new()
        .runtime_config(runtime)
        .plugin(SecurityPlugin::new())
        .plugins_with(move |_config| connect(database_config, newsroom))
        .run()
        .await
}

async fn connect(
    database_config: Arc<DatabaseConfig>,
    newsroom: Arc<NewsroomConfig>,
) -> kxed::Result<(SessionPlugin, AuthPlugin, FlyAccountPlugin, LivecellPlugin)> {
    let database = db::open(&database_config).await?;

    let service = Arc::new(SeaOrmAccountService::new(database.clone(), newsroom.totp_key(), "newsroom")?);
    let store = store::Store::new(database.clone(), service.clone());
    seed::seed(&service, &store, newsroom.seed_password.expose_secret()).await?;
    SqlAuthStore::migrate(&database, ActorIdKind::BigInt).await?;
    let auth_store = SqlAuthStore::new(database.clone(), "newsroom").await?;
    SqlSessionStore::migrate(&database).await?;
    let sessions = SqlSessionStore::new(database).await?;

    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/articles", service)?);
    let articles = articles::Articles::new(store);
    let plugin = LivecellPlugin::new()
        .layout(Layout::new().styles([style!(file: "assets/app.css")]));
    Panel::new("newsroom", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .brand(Brand::make("Newsroom"))
        .page("/", "Dashboard", || home::Home)
        .resource(move || articles.clone())
        .register(&plugin.runtime())?;

    let auth = AuthPlugin::new().with_store(Arc::new(auth_store), accounts.clone()).with_sessions();
    Ok((SessionPlugin::sql(sessions), auth, FlyAccountPlugin::new(accounts), plugin))
}

fn load_config() -> kxed::Result<(Arc<DatabaseConfig>, Arc<NewsroomConfig>, RuntimeConfig)> {
    let runtime = RuntimeConfig::load()?;
    let repository = runtime.repository();
    let database_config = repository.section::<DatabaseConfig>()?;
    let newsroom = repository.section::<NewsroomConfig>()?;
    Ok((database_config, newsroom, runtime))
}
```

`main` 只有一条路径。`SecurityPlugin` 不连外部服务，直接用 `plugin` 注册；要连库才能构造的四个 plugin 共用同一个库、账户 service 与 `accounts`，放进 `plugins_with` 的闭包里一起构造，闭包返回它们组成的元组。`KXED_CONFIG_CHECK=1` 预检不执行闭包，不连库、不迁移也不 seed，按元组里的类型认领 `session`、`auth`、`livecell` 等 section 并做 Livecell 转发判定；正式启动在配置校验通过后、Fabric 启动前执行闭包，连库失败时不启动任何 plugin。闭包里的 plugin 在预检时没有实例，预检执行各类型的 `Plugin::check_type_config`：`FlyAccountPlugin` 总走 session 认证，session cookie 不是 HTTP-only 或不是 `path=/` 时预检就以 78 退出；`livecell.assets.local_dir`、`publish_dir` 设了值却不是已存在的目录时同样以 78 退出。依赖实例的判定（`AuthPlugin` 的 guard 与 `AuthStore` 声明，`server.http.max_body_bytes`、`security.body_limit_bytes` 不小于 `LivecellPlugin` 的上传上限，`livecell.i18n.supported` 的每种语言都在 Panel 目录里，账户路由没有被 `auth.required_paths` 收紧，`AuthPlugin::with_sessions` 有 `SessionPlugin` 提供 session）和进程内实现面（`SqlSessionStore`、`SqlAuthStore` 要连上库才知道是不是内存 SQLite）在正式启动时判定：body 上限与语言目录在 `LivecellPlugin` 的 build，依赖图在全部 plugin build 之前，其余在各 plugin 的 start。

`Articles` 与 `Panel` 都在闭包里构造，那时还没有 `AppCtx`。页面动作要提交 Task、发布 Event 或调用 Resident 时，构造 service 前先取 `plugin.app_ctx()`，把这个 `LivecellAppCtx` 交给 service，`run_action` 里用 `get()` 取 `AppCtx` 再调用 `submit`、`emit`；句柄在 `LivecellPlugin` start 之后才可用。调用失败用 `resource_error_of(error)` 转成 `ResourceError`，结果未知的提交会显示「先核对再重试」，不会被当成可重试。写法见 [Livecell 页面动作调用 kxed 能力](LIVECELL.md#页面动作调用-kxed-能力)。

`SessionPlugin::sql` 用应用传入的 store，这时 `session.backend` 必须保持缺省的 `auto`，写成别的值启动失败。自定义 `SessionBackend` 用 `kxed::plugins::session::async_trait::async_trait`，不必单独依赖 async-trait；日志用 `kxed::tracing`，JSON 用 `kxed::serde_json`。合同与撤销规则见 [Fly 合同](FLY.md#账户与会话) 与 [认证合同](AUTH.md)。

### 验证

本机用明文 HTTP 访问，所以关掉 session cookie 的 `Secure` 标记，部署到 HTTPS 后保持默认值 `true`：

```bash run
KXED__SESSION__COOKIE__SECURE=false \
KXED__DATABASE__URL="sqlite://$PWD/newsroom.sqlite?mode=rwc" \
KXED__NEWSROOM__TOTP_KEY=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f \
KXED__NEWSROOM__SEED_PASSWORD=newsroom-demo-password \
  cargo run
```

未登录时打开文章列表被拒绝；用 `alice` 登录、选租户 `acme` 后再打开同一个地址。登录表单与租户表单都带 CSRF 字段，命令先取表单页里的 `csrf` 再提交，带 cookie 的写请求还要发同源 `Origin`，cookie 存在 `cookies.txt`：

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/t/acme/articles
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/login | sed -n 's/.*name="csrf" type="hidden" value="\([^"]*\)".*/\1/p')
curl --silent --output /dev/null --write-out '%{http_code} %header{location}\n' --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode username=alice --data-urlencode password=newsroom-demo-password http://127.0.0.1:8080/account/login
CSRF=$(curl --silent --cookie cookies.txt --cookie-jar cookies.txt http://127.0.0.1:8080/account/profile | sed -n 's/.*name="csrf" type="hidden" value="\([^"]*\)".*/\1/p')
curl --silent --output /dev/null --write-out '%{http_code} %header{location}\n' --cookie cookies.txt --cookie-jar cookies.txt -H 'Origin: http://127.0.0.1:8080' --data-urlencode "csrf=$CSRF" --data-urlencode tenant=acme http://127.0.0.1:8080/account/tenant
curl --silent --cookie cookies.txt http://127.0.0.1:8080/t/acme/articles | grep -o 'Ship the admin panel' | head -n 1
```

预期输出，依次是未登录被拒、登录成功进入账户页、选租户后进入文章列表、列表里的文章：

```text output
401
303 /account/profile
303 /t/acme/articles
Ship the admin panel
```

浏览器里未登录打开 Panel 地址时，页面带你去 `/account/login`；登录后在账户页选租户进入文章列表。

起第二个进程时给它同一个 `KXED__DATABASE__URL`、同一把 `KXED__NEWSROOM__TOTP_KEY`；`SecurityPlugin` 的限流默认按进程计数，集群里每个进程都要设 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=rate_limit`（或按[接线](#接线)一节启用 `security-redis` feature、注册 `RedisPlugin` 并设 `KXED__REDIS__URL` 共用计数），否则启动失败。再按[上手教程第 8 节](GUIDE.md#8-跑多进程)配 Fabric 地址与 `expected_nodes`：在 A 上登录得到的 cookie 到 B 上同样有效，页面固定在 owner 进程，其他进程透明转发。可运行的多租户、多角色版本是 [fly-tenant](../examples/fly-tenant/README.md)，由 `cargo xtask fly-cluster` 用多个真实进程覆盖。

### 部署到反向代理之后

常见部署是进程绑 `127.0.0.1:8080`，同一台机器上的 Caddy 或 NGINX 终止 TLS 后转发过来。这时每个请求的连接对端都是代理的 `127.0.0.1`。如果仍按 `peer` 取来源，全站只有一个来源失败计数：任何人在限流窗口内连续输错密码，所有用户（包括密码正确的）都会被拒绝登录。Security 的按来源限流和 Livecell 转发准入的按来源限速也会塌成同一个桶。

代理必须用客户端真实地址覆盖 `X-Forwarded-For`（不是追加到客户端自带的值后面）。然后把策略改成 `forwarded_headers`，不用改代码：

```toml
[trusted_proxy]
policy = "forwarded_headers"
```

也可以用环境变量 `KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers`。只有当 HTTP 端口只能经这个代理访问时才能这样设置，否则客户端可以自己写转发头冒充别的来源。账户路由默认跟随 Security 的策略；需要单独设置时用 `fly.accounts.trusted_proxy`（`inherit`、`peer`、`forwarded_headers`），规则见 [Fly 合同的账户与会话](FLY.md#账户与会话)。

没有注册 `SecurityPlugin`，或者注册了但没有设置 `security.trusted_proxy.policy`，而 `fly.accounts.trusted_proxy` 又保持 `inherit` 时，`FlyAccountPlugin` 启动时会写一条 `category = "security"` 的 warn，说明登录来源只能取连接对端。

## 下一步

| 接下来要做的事 | 读这一份 |
|---|---|
| 登录态、可撤销 token、session 与 JWT 的边界，撤销合同 | [`AUTH.md`](AUTH.md) |
| Resource、Panel、账户 service 的完整合同 | [`FLY.md`](FLY.md) |
| N>1 时页面归址、转发与重挂 | [`LIVECELL.md`](LIVECELL.md) 第 8.2 节 |
| 字段、表格、动作与面板组件 | [`SDUI.md`](SDUI.md) |
| 多进程部署要核对的共享存储与代理设置 | [Livecell 多进程](../deploy/README.md#livecell-多进程) |
