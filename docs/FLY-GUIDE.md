# Fly CRUD 教程

本教程从空目录创建一个内存数据驱动的 CRUD 应用，包含列表、新建、详情、编辑和侧栏导航。它使用独立 Fly 应用层，字段与布局由 SDUI 提供。完整行为见 [Fly 合同](FLY.md)。

本节的导入路径写成 facade 形式，适用于依赖 `kxed` crate 的应用。直接依赖 Livecell 各独立 crate 时按下表替换，其余不变。

| facade 路径 | 直接依赖 crate 时的路径 | 内容 |
|---|---|---|
| `kxed::plugins::livecell::` | `kxed_livecell::` | runtime 层：`LiveComponent`、`Html`、`elements`、`style!`、`Layout` |
| `kxed::plugins::livecell::sdui::` | `kxed_livecell_sdui::` | 基础组件：`Schema`、字段、表格、`PanelLayout`、`ResourcePage` |
| `kxed::plugins::livecell::fly::` | `kxed_livecell_fly::` | 应用层：`ResourceContract`、CRUD 页面与路由 |
| `kxed::plugins::livecell::LivecellPlugin` | `kxed_plugin_livecell::LivecellPlugin` | host adapter：页面路由与 lifecycle |

schema 层整体 re-export 了 runtime 层，因此 `sdui::` 一条路径就能取到两层的全部公开类型。直接 crate 与 facade 路径指向相同类型。

## 1. 工程骨架

```text
newsroom/
  Cargo.toml
  assets/
    app.css
  src/
    main.rs
```

```toml
[package]
name = "newsroom"
version = "0.1.0"
edition = "2021"
rust-version = "1.98"

[dependencies]
kxed = { version = "0.1", features = ["livecell-fly"] }
```

`livecell-fly` 隐含 `livecell-sdui` 与 `livecell`，选入应用层、基础组件与 runtime。只使用基础组件时选 `livecell-sdui`，只写自有 HTML 时选 `livecell`。`serde_json` 与 `tokio` 由 facade re-export，不必写进依赖表。

`assets/app.css` 必须在编译前就存在：`style!(file: ...)` 展开成 `include_str!`，缺文件是编译错误而不是运行期 404。

## 2. assets/app.css

```css
/* 覆盖内置主题变量。深浅两档共用同一条声明，light-dark() 按 color-scheme 选值。 */
:root {
  --kxed-primary: light-dark(#0f766e, #2dd4bf);
  --kxed-radius: 0.375rem;
}

/* 应用自有的语义 class，只在本工程的页面里使用。 */
.newsroom-hint {
  margin: 0;
  color: var(--kxed-muted);
  font-size: 0.875rem;
}
```

样式使用普通 CSS 文件与语义 class。不使用 Tailwind CSS、utility CSS framework 或 PostCSS。

## 3. src/main.rs

```rust
use kxed::plugins::livecell::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::fly::{
    CreatePage, EditPage, ListPage, RecordTarget, ResourceAccess, ResourceContract, ResourceError, ResourceFuture,
    ResourceRoutes, ViewPage,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, Brand, ComponentEvent, ComponentFuture, ContentWidth,
    Dehydrator, EventContext, Html, Infolist, LiveComponent, MemoryRecords,
    MountContext, Navigation, NavigationGroup, NavigationItem, PanelLayout, RecordSource,
    RenderContext, ResolvedNavigation, Rule, Schema, SchemaRender, Select, SelectOption, Style, Table,
    TableQuery, TableState, TextColumn, TextEntry, TextInput, Textarea, Validator, Viewer,
};
use kxed::plugins::livecell::{style, Layout, LivecellPlugin};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const HTTP_BIND: &str = "127.0.0.1:18083";

#[derive(Default)]
struct ArticleData {
    rows: Vec<Value>,
    next_id: u64,
}

/// 页面共享同一份数据，避免每次创建组件时重置记录。
#[derive(Clone, Default)]
struct Articles(Arc<Mutex<ArticleData>>);

impl Articles {
    fn seed() -> Self {
        let articles = Self::default();
        {
            let mut data = articles.data();
            data.rows = vec![
                json!({"id": 1, "title": "Ship the admin panel", "status": "published", "body": "Panel skeleton, navigation and one resource."}),
                json!({"id": 2, "title": "Draft the release notes", "status": "draft", "body": "Collect the changes worth announcing."}),
                json!({"id": 3, "title": "Interview the on-call team", "status": "draft", "body": "Ask what breaks most often."}),
            ];
            data.next_id = 4;
        }
        articles
    }

    fn data(&self) -> std::sync::MutexGuard<'_, ArticleData> {
        self.0.lock().expect("article data")
    }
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
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/articles")
    }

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

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("title").label("Title"))
            .entry(TextEntry::make("status").label("Status"))
            .entry(TextEntry::make("body").label("Body"))
    }

    fn validator() -> Validator {
        Validator::new().field(&title_field())
    }

    fn dehydrator() -> Dehydrator {
        Dehydrator::new()
            .field(&title_field())
            .field(&status_field())
            .field(&body_field())
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record.get("id").and_then(Value::as_u64).unwrap_or_default()
    }

    // 公开示例允许全部操作；有身份与租户的数据必须查询实际权限。
    fn access<'a>(&'a self, _viewer: &'a Viewer, _id: Option<&'a u64>) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async { Ok(ResourceAccess::all()) })
    }

    /// 每次取数都复制一份当前快照，写操作之后的查询立刻反映新数据。
    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        let rows = self.0.clone();
        record_loader(move |query: TableQuery| {
            let snapshot = rows.lock().expect("article data").rows.clone();
            async move {
                MemoryRecords::new(snapshot)
                    .searchable(["title", "body"])
                    .load(&query)
                    .await
            }
        })
    }

    fn find<'a>(&'a self, _viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, Value> {
        Box::pin(async move {
            self.data()
                .rows
                .iter()
                .find(|row| Self::record_id(row) == *id)
                .cloned()
                .ok_or_else(|| ResourceError::not_found("Article not found"))
        })
    }

    fn create<'a>(&'a self, _viewer: &'a Viewer, data: &'a Value) -> ResourceFuture<'a, u64> {
        let title = cell_text(data.get("title"));
        let status = cell_text(data.get("status"));
        let body = cell_text(data.get("body"));
        Box::pin(async move {
            let mut articles = self.data();
            let id = articles.next_id;
            articles.next_id += 1;
            articles
                .rows
                .push(json!({"id": id, "title": title, "status": status, "body": body}));
            Ok(id)
        })
    }

    fn update<'a>(&'a self, _viewer: &'a Viewer, id: &'a u64, data: &'a Value) -> ResourceFuture<'a, ()> {
        let title = cell_text(data.get("title"));
        let status = cell_text(data.get("status"));
        let body = cell_text(data.get("body"));
        Box::pin(async move {
            let mut articles = self.data();
            let Some(row) = articles
                .rows
                .iter_mut()
                .find(|row| Self::record_id(row) == *id)
            else {
                return Err(ResourceError::not_found("Article not found"));
            };
            row["title"] = json!(title);
            row["status"] = json!(status);
            row["body"] = json!(body);
            Ok(())
        })
    }

    fn delete<'a>(&'a self, _viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, ()> {
        Box::pin(async move {
            let mut articles = self.data();
            let before = articles.rows.len();
            articles.rows.retain(|row| Self::record_id(row) != *id);
            if articles.rows.len() == before {
                return Err(ResourceError::not_found("Article not found"));
            }
            Ok(())
        })
    }
}

fn navigation() -> Navigation {
    Navigation::new().group(NavigationGroup::make("Newsroom").items([
        NavigationItem::make("Dashboard", "/"),
        NavigationItem::make("Articles", "/articles"),
    ]))
}

/// 侧栏、导航与主题开关每一页都要，因此做成 wrapper：内层页面只管自己的内容，
/// 骨架由这里统一给出，`LiveComponent` 的方法逐个转发给内层。
struct Panel<C> {
    inner: C,
    navigation: ResolvedNavigation,
}

impl<C> Panel<C> {
    fn new(inner: C) -> Self {
        Self {
            inner,
            navigation: ResolvedNavigation::default(),
        }
    }
}

impl<C: LiveComponent> LiveComponent for Panel<C> {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        // render 同步执行，导航必须在挂载时准备好。
        self.navigation = navigation().resolve_public(context.path());
        self.inner.mount(context)
    }

    fn title(&self) -> Option<String> {
        self.inner.title()
    }

    fn heading(&self) -> Option<String> {
        self.inner.heading()
    }

    fn subheading(&self) -> Option<String> {
        self.inner.subheading()
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.inner.event(event, context)
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let body = self.inner.render(context);
        context.render(
            PanelLayout::make()
                .brand(Brand::make("Newsroom").url("/"))
                .navigation(self.navigation.clone())
                .breadcrumb_from_navigation()
                .width(ContentWidth::Wide)
                .child(body),
        )
    }

    fn schema_state(&self) -> Value {
        self.inner.schema_state()
    }

    fn styles(&self) -> Vec<Style> {
        self.inner.styles()
    }
}

struct Home;

impl LiveComponent for Home {
    fn title(&self) -> Option<String> {
        Some("Newsroom".to_string())
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(format!("unknown event {}", event.target)) })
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

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let articles = Articles::seed();
    let routes = Articles::routes();
    let (list, create, view, edit) = (
        articles.clone(),
        articles.clone(),
        articles.clone(),
        articles,
    );
    let plugin = LivecellPlugin::new()
        .layout(Layout::new().styles([style!(file: "assets/app.css")]))
        .page("/", || Panel::new(Home))?
        .page(routes.index_pattern(), move || {
            Panel::new(ListPage::new(list.clone()).record_target(RecordTarget::View))
        })?
        .page(routes.create_pattern(), move || {
            Panel::new(CreatePage::new(create.clone()))
        })?
        .page(routes.view_pattern(), move || {
            Panel::new(ViewPage::new(view.clone()))
        })?
        .page(routes.edit_pattern(), move || {
            Panel::new(EditPage::new(edit.clone()))
        })?;
    App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .http_bind(HTTP_BIND.parse()?)
        .plugin(plugin)
        .run()
        .await
}
```

三处顺序与写法是必须的，改了会静默失效：

- `PanelLayout` 的 `breadcrumb_from_navigation()` 读的是已经设进去的导航树，必须排在 `navigation(...)` 之后。
- `Panel` 必须转发 `schema_state()`：`CreatePage` 与 `EditPage` 的表单取值经它到达 `RenderContext`，不转发表单每次渲染都是空的。
- `Panel` 必须转发 `styles()`：四个 Resource 页面的样式表在各自的 `styles()` 里交出，不转发它就进不了首屏，页面只剩底座主题。`query`、`scripts` 与 `drop_component` 同样是 `LiveComponent` 的方法，用到时按同一形式各加一行转发。

`RuntimeConfig::ephemeral()` 分配 loopback 临时端口，随后的 `http_bind` 指定固定 HTTP 地址。读取配置文件与环境变量的部署使用 `RuntimeConfig::load()`。

## 4. 跑起来

```bash
cargo generate-lockfile
cargo run --locked
```

打开 `http://127.0.0.1:18083/`，页面上是：

- 左侧固定侧栏：品牌名 `Newsroom`，`Newsroom` 分组下 `Dashboard` 与 `Articles` 两条，当前页那条是激活态；
- 顶栏：侧栏折叠按钮、面包屑、深浅色主题开关，折叠态与主题档位存在浏览器 localStorage；
- 内容区：`Newsroom` 标题与一行说明。

点侧栏的 `Articles`：地址变成 `/articles`，页面不整页刷新，只有内容区被 morph 成文章列表。列表里有 `Title`、`Status`、`Body` 三列，`Title` 与 `Status` 表头可排序，工具条上有搜索框，每行末尾一个删除按钮，右上角是 `New Article` 链接。

在搜索框里输入：搜索词写进地址栏的 query，刷新与浏览器回退都停在同一份结果上。表格状态不从进程内存恢复，换进程重挂后仍是同一页。

点某一行：进 `/articles/{id}` 详情页，只读字段由 `infolist()` 给出，右上角是 `Edit`。点 `Edit` 进 `/articles/{id}/edit`，改完 `Save` 落到 `update()`，弹出通知 `Article saved`。标题清空再保存会被 `validator()` 拦下，字段下方出现错误文案，`update()` 不会被调用。

点 `New Article` 进 `/articles/create`，填标题后 `Create` 落到 `create()`，通知 `Article created`，随后跳回列表页。行末的删除按钮先弹确认框 `Delete record`，确认后落到 `delete()`。

## 5. 四个页面各自要什么

四条路由由 `ResourceRoutes::new("/articles")` 派生：`index_pattern()`、`create_pattern()`、`view_pattern()` 与 `edit_pattern()` 各给一条，`patterns()` 按注册顺序一次给全四条。每个页面骨架只调用契约里它需要的那几个方法，缺哪个就补哪个。

| 页面 | 路由 pattern | 调用的契约方法 |
|---|---|---|
| `ListPage` | `/articles` | `table`、`records`、`key_field`、`plural_label`、`label`、`delete` |
| `CreatePage` | `/articles/create` | `form`、`blank_form`、`mount_form`、`validator`、`dehydrator`、`create`、`label` |
| `ViewPage` | `/articles/{id}` | `find`、`record_value`、`infolist`、`record_label`、`label` |
| `EditPage` | `/articles/{id}/edit` | `find`、`record_value`、`mount_form`、`form`、`validator`、`dehydrator`、`update`、`delete`、`record_label` |

从列表页走到另外三页要动的只有两处：注册对应 pattern 的 `.page(...)`，以及决定整行点击去哪里的 `record_target`。`RecordTarget::View` 去详情页，`RecordTarget::Edit`（默认值）去编辑页，`RecordTarget::None` 不给整行链接。指向一个没注册的 pattern 会得到 404，因此删掉某一页时要同时改 `record_target`。

页头上的动作同样可以摘掉：`ListPage::without_row_delete()` 去掉行内删除，`ViewPage::without_edit()` 去掉详情页的编辑入口，`EditPage::without_delete()` 去掉编辑页的删除动作。`ViewPage` 默认只读，要在详情页删除得显式调用 `ViewPage::deletable()`。

`validator()` 与 `dehydrator()` 默认是空的：不列进去的字段，浏览器约束属性就是唯一防线，disabled 字段也会原样进 `create` 与 `update`。凡是声明了 `Rule` 或需要归一的字段都要在这两处列出来。

## 6. 生命周期与部署

`render` 是同步的，取数只能在 `mount` 与 event 里做。导航可见树、表格记录与详情数据都要预先算好存进组件，`render` 只把已经算好的东西写成 HTML。上面的 `Panel::mount` 就是这条规则的最小形态；`Navigation::resolve` 是异步裁剪，必须在 `mount` 里 await 之后把 `ResolvedNavigation` 存起来，`Navigation::resolve_public` 是同步的不裁权版本。

`MountReason::Initial` 表示业务首次进入。`Navigate` 是 SPA 换页，`Remount` 是换进程重建，两者都会再执行 `mount`。在 `ResourceContract::mount_form(viewer, reason, form)` 中，首次进入的副作用应只在 `reason == MountReason::Initial` 时执行。该条件不能保证业务操作全局唯一；重挂期间旧 page 与新 page 可能同时存活，service 仍需通过持久幂等键或条件写防止重复副作用。需要串行实体状态时使用 Resident，并遵守其存储 fence 合同。

N>1 部署下 `UploadHandler` 必须写全集群可读的共享存储。page 状态在持有它的进程内存里，上传票据却可能由任意接入节点发起，写进程本地目录会静默成功而另一个节点读不到。对象存储、共享卷或集中存储都可以，本地相对路径不行；`livecell.assets.local_dir` 指向的本地覆盖目录内容同样必须全集群一致，否则同一个资产 URL 会在不同进程返回不同内容。可运行样例是 [livecell-cluster](../examples/livecell-cluster/README.md)。

组件树不执行 SQL。`RecordSource::load(&TableQuery)` 提供表格数据；`ResourceContract` 的 `find`、`create`、`update`、`delete` 调用应用 service。框架不从模型元数据推断表单与表格。

Fly 在每次页面加载、事件和列表查询时检查 `access`。`records(viewer)` 与四个数据操作接收可信 `Viewer`，service 必须在每条查询、总数统计与写入中包含租户条件。
