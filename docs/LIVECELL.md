# kxed Livecell 底座合同

## 0. 起步：一个完整可跑的管理面板

这一节从空目录做出一个能在浏览器里打开的 admin 面板：一份内存数据、一个 Resource 契约、列表加新建加详情加编辑四个页面、一条侧栏导航。后面的章节是合同细节，第一次接触先照这一节跑通。

本节的导入路径写成 facade 形式，适用于依赖 `kxed` crate 的应用。直接依赖 Livecell 各独立 crate 时按下表替换，其余不变。

| facade 路径 | 直接依赖 crate 时的路径 | 内容 |
|---|---|---|
| `kxed::plugins::livecell::` | `kxed_livecell::` | runtime 层：`LiveComponent`、`Html`、`elements`、`style!`、`Layout` |
| `kxed::plugins::livecell::sdui::` | `kxed_livecell_sdui::` | 基础组件：`Schema`、字段、表格、`PanelLayout`、`ResourcePage` |
| `kxed::plugins::livecell::fly::` | `kxed_livecell_fly::` | 应用层：`ResourceContract`、CRUD 页面与路由 |
| `kxed::plugins::livecell::LivecellPlugin` | `kxed_plugin_livecell::LivecellPlugin` | host adapter：页面路由与 lifecycle |

schema 层整体 re-export 了 runtime 层，因此 `sdui::` 一条路径就能取到两层的全部公开类型。本文其余章节用 `kxed_livecell_sdui::` 直接 crate 路径写，含义相同。

### 0.1 工程骨架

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

### 0.2 assets/app.css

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

### 0.3 src/main.rs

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

/// 进程内的文章表。起步工程不接数据库，五个数据操作真的改这份集合，页面因此看得到结果。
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
        // 可见树在 render 之外算好：render 是同步的，裁剪与取数都进不去。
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

/// 面板首页。它不取数，标题与说明就是全部内容，侧栏由外层 `Panel` 提供。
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

`RuntimeConfig::ephemeral()` 分配 loopback 临时端口，随后的 `http_bind` 把 HTTP 面钉在固定地址上，适合本地起步。读配置文件与环境变量的部署改用 `RuntimeConfig::load()`。

### 0.4 跑起来

```bash
cargo run
```

打开 `http://127.0.0.1:18083/`，页面上是：

- 左侧固定侧栏：品牌名 `Newsroom`，`Newsroom` 分组下 `Dashboard` 与 `Articles` 两条，当前页那条是激活态；
- 顶栏：侧栏折叠按钮、面包屑、深浅色主题开关，折叠态与主题档位存在浏览器 localStorage；
- 内容区：`Newsroom` 标题与一行说明。

点侧栏的 `Articles`：地址变成 `/articles`，页面不整页刷新，只有内容区被 morph 成文章列表。列表里有 `Title`、`Status`、`Body` 三列，`Title` 与 `Status` 表头可排序，工具条上有搜索框，每行末尾一个删除按钮，右上角是 `New Article` 链接。

在搜索框里输入：搜索词写进地址栏的 query，刷新与浏览器回退都停在同一份结果上。表格状态不从进程内存恢复，换进程重挂后仍是同一页。

点某一行：进 `/articles/{id}` 详情页，只读字段由 `infolist()` 给出，右上角是 `Edit`。点 `Edit` 进 `/articles/{id}/edit`，改完 `Save` 落到 `update()`，弹出通知 `Article saved`。标题清空再保存会被 `validator()` 拦下，字段下方出现错误文案，`update()` 不会被调用。

点 `New Article` 进 `/articles/create`，填标题后 `Create` 落到 `create()`，通知 `Article created`，随后跳回列表页。行末的删除按钮先弹确认框 `Delete record`，确认后落到 `delete()`。

### 0.5 四个页面各自要什么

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

### 0.6 常见卡点

`render` 是同步的，取数只能在 `mount` 与 event 里做。导航可见树、表格记录与详情数据都要预先算好存进组件，`render` 只把已经算好的东西写成 HTML。上面的 `Panel::mount` 就是这条规则的最小形态；`Navigation::resolve` 是异步裁剪，必须在 `mount` 里 await 之后把 `ResolvedNavigation` 存起来，`Navigation::resolve_public` 是同步的不裁权版本。

`MountReason::Initial` 才是业务首次进入。`Navigate` 是 SPA 换页，`Remount` 是换进程重建，两者都会再跑一次 `mount`。占号、写草稿、发通知这类一次性副作用放在 `ResourceContract::mount_form(viewer, reason, form)` 里，并且只在 `reason == MountReason::Initial` 时执行，否则一次重挂就会写出第二份草稿与第二条通知。要求全局唯一的语义不属于 page：重挂窗口内旧 page 与新 page 可以同时存活，唯一性必须落在 Resident 上。

N>1 部署下 `UploadHandler` 必须写全集群可读的共享存储。page 状态在持有它的进程内存里，上传票据却可能由任意接入节点发起，写进程本地目录会静默成功而另一个节点读不到。对象存储、共享卷或集中存储都可以，本地相对路径不行；`livecell.assets.local_dir` 指向的本地覆盖目录内容同样必须全集群一致，否则同一个资产 URL 会在不同进程返回不同内容。可运行样例是 `examples/livecell-cluster`。

组件树不执行 SQL。`RecordSource::load(&TableQuery)` 是表格取数的唯一入口，`ResourceContract` 的 `find`、`create`、`update`、`delete` 是写入口，它们各自调用应用自己的 service，框架不从模型元数据推断表单与表格。

Fly 在每次页面加载、事件和列表查询时检查 `access`。`records(viewer)` 与四个数据操作接收可信 `Viewer`，service 必须在每条查询、总数统计与写入中包含租户条件。

## 1. 定位

`kxed-livecell` 是 kxed 的官方 Server-Driven UI (SDUI) framework，Rust crate 名为 `kxed_livecell`。UI 结构、内容和行为由服务端 Rust 定义，浏览器只负责渲染与事件回传；目标客户端是浏览器，因此 schema 继续绑定 HTML 语义。

runtime、SDUI 和 Fly 分属独立 crate，再由官方 host adapter 接入 HTTP/WebSocket：

| package | 层 | 内容 |
|---|---|---|
| `kxed-livecell` | 组件 runtime | page、component lifecycle、HTML-over-the-wire、类型化 HTML 构建、morph、字段值存储、session、browser runtime |
| `kxed-livecell-sdui` | schema 层 | `Schema` 声明契约、字段、布局、动作、`ElementKind` 主题槽位 |
| `kxed-livecell-fly` | 应用层 | `ResourceContract`、CRUD 页面、路由和 service 调用 |
| `kxed-plugin-livecell` | host adapter | `LivecellPlugin`、HTTP/WebSocket route、资产路由、Pinned 归址、跨节点转发、remount 决策、`livecell.*` 配置 |

基础分层是 `kxed-livecell <- kxed-livecell-sdui <- kxed-livecell-fly`。adapter 依赖 `kxed-core`、runtime 与可选 SDUI，不反向依赖 Fly、facade 或 Fabric。

facade feature `livecell` 选入 adapter 与 runtime，`livecell-sdui` 追加基础组件，`livecell-fly` 再追加应用层；三层分别从 `kxed::plugins::livecell`、`sdui` 和 `fly` 路径导入。不使用 facade 的应用直接依赖所需 crate，在自己的组合根里注册 `LivecellPlugin::new()`。

SDUI 提供面板、表单和表格等基础组件。Fly 将它们组合成 Resource 页面并调用应用 service；表单、表格和显示投影显式声明，不从数据库模型自动开放字段。

调用方声明 page、component、字段和 handler，不编写 Livecell transport route、WebSocket loop、snapshot、morph、CSRF、Layout runtime 或 topic subscription glue。

```text
application -> kxed facade -> kxed-plugin-livecell -> kxed-livecell
                                      |
                                      +-> kxed-core public plugin and transport contracts
```

engine crate 不依赖 facade `kxed`、`kxed-core` 或 Fabric，避免 `kxed -> kxed-livecell -> kxed` 的 Cargo cycle；第三方依赖按成熟度和维护状态选择。adapter 把公开 HTTP、WebSocket、Identity、Presence、topic、push 和 plugin lifecycle host contract 注入 engine。adapter 自己也不依赖 Fabric：跨节点投递抽象成 adapter 侧的 `LivecellMesh` SPI，由 facade 用 Fabric 实现并在 plugin 注册前反向注入。Pinned tag 归址与 `KIND_PLUGIN_SESSION` 消息面因此完成跨节点代理与重挂，而 `NodeId` 不出现在两层的公开 API 里，见「多进程与部署」和「kxed 通用接缝」。

## 2. 固定边界

组件 runtime 层拥有：

- page 和 component registry；
- `mount -> event -> render -> drop` 生命周期；
- server component state、URL state、validation state 与字段值存储；
- 类型化 HTML 元素构建、escaping、stable DOM identity 和 morph response；
- Layout、标准 CSS 文件、Alpine.js 和 Livecell browser runtime 资产；
- 资产三层解析：`assets.local_dir` 本地覆盖、`assets.publish_dir` 导出、`assets.base_url` 引用前缀；
- `Document` 的具名 slot、`<body>` 属性与深色模式首屏属性，以及页面文案载体 `PageChrome`；
- `ViewerProfile` SPI：`Viewer` 的显示名、头像、角色与租户列表由宿主注入；
- event、navigation、redirect、notification 和 realtime wire protocol；
- CSRF、revision、event deduplication、payload validation 和 private topic policy；
- connection recovery、subscription recovery 和 bounded session ownership。

schema 层拥有：

- `Schema`、`SchemaNode`、`SchemaComponent` 与 `IntoSchema` 声明契约；
- 字段：`TextInput`、`Textarea`、`NumberInput`、`Select`、`Checkbox`、`CheckboxList`、`Radio`、`Toggle`、`ToggleButtons`、`Slider`、`DatePicker`、`DateTimePicker`、`TimePicker`、`ColorPicker`、`TagsInput`、`KeyValue`、`Repeater`、`Builder`、`FileUpload`、`Hidden`、`Placeholder`；
- 编辑器字段：`RichText`（Trix 富文本）、`CodeEditor`（Prism 代码）、`MarkdownEditor`（服务端渲染预览），配套 `RichTextTool`、`RichTextToolGroup`、`CodeLanguage`、`MarkdownButton` 与 `markdown_to_html`、`markdown_body`；
- 字段附属取值：`SelectOption`、`RadioOption`、`CheckboxOption`、`ToggleButtonOption`、`BuilderType`、`BuilderBlock`、`RepeaterItem`、`RepeaterColumn`、`KeyValueEntry`、`GridDirection`、`FilePanelLayout`；
- 字段通用层：`Field`、`FieldChrome`、`AsField`、`PreparedField`、`FieldSlots`、`ColumnSpan` 与状态属性 `StateAttrs`、`StateTrigger`、`StateAttributes`；
- 校验：`Rule`、`Validator`、`RuleCheck`、`is_empty_value`；提交面：`Dehydrate`、`Dehydrator`、`TextTransform`；
- 布局：`Grid`、`GridColumns`、`Group`、`FusedGroup`、`Section`、`Fieldset`、`Tabs`、`Tab`、`Wizard`、`Step`、`Split`，以及 URL 键工具 `tab_url_key`、`TAB_KEY` 与折叠态命名空间 `SECTION_FIELD_ROOT`；
- 动作：`Action`、`ActionChrome`、`ActionGroup`、`ActionGroupAlignment`、`Button`、`Link`、`Modal`，以及预制 `CreateAction`、`EditAction`、`ViewAction`、`DeleteAction`、`ReplicateAction`；
- 表格：`Table`、`TableState`、`TableQuery`、`TableUrl`、`RecordSource`、`RecordPage`、`RecordGroup`、`RecordLink`、`TableGroup`、`TableReorder`；
- 筛选：`TableFilter`、`PreparedFilter`、`SelectFilter`、`FilterOption`、`TernaryFilter`、`DateRangeFilter`、`CustomFilter`；
- 列：`Column`、`TableColumn`、`PreparedColumn`、`column_style`，以及 `TextColumn`、`IconColumn`、`ImageColumn`、`ColorColumn`、`BadgeColumn`、`ProgressColumn`、`RatingColumn`、`DateColumn`、`SelectColumn`、`ToggleColumn`、`CheckboxColumn`、`TextInputColumn`；
- 只读详情：`Infolist`、`Entry`、`PreparedEntry`、`InfolistEntry`、`Split`，以及 `TextEntry`、`IconEntry`、`ImageEntry`、`ColorEntry`、`ListEntry`、`RepeatableEntry`、`KeyValuesEntry`、`BooleanEntry`、`UrlEntry`、`CodeEntry`；
- entry 装饰：`EntryAlign`、`EntrySize`、`EntryWeight`、`EntryDefault`、`IconPosition`；
- 仪表盘：`Widgets`、`Widget`、`WidgetChrome`、`StatWidget`、`Stat`、`ChartWidget`、`ChartSeries`、`ChartKind`，以及服务端 SVG 坐标计算 `Bounds`、`Plot`、`svg_number`、`tick_label`；
- 通知：`Notification`、`NotificationDuration`、`NotificationTheme`、`notification_renderer` 与 `LEVEL_INFO`、`LEVEL_SUCCESS`、`LEVEL_WARNING`、`LEVEL_DANGER`；
- 面板骨架：`PanelLayout`、`ContentWidth`、`Brand`、`ThemeSwitch`、`Breadcrumb`、`BreadcrumbItem`、`SubNavigation`；
- 导航：`Navigation`、`NavigationGroup`、`NavigationItem`、`NavigationActive`、`NavigationBadge`、`NavigationAccess`、`AllowAllNavigation`、`navigation_access`、`ResolvedNavigation`、`ResolvedGroup`、`ResolvedItem`、`navigation_badge_target`、`navigation_badge_html`；
- 页面组件：`ResourcePage`、`FormState`、`Dashboard`、`page_message` 与 `render_form`；
- 账户域：`GlobalSearch`、`GlobalSearchState`、`GlobalSearchSource`、`SearchQuery`、`SearchResult`、`SearchStatus`、`SearchEvent`、`SearchError`、`search_loader`、`UserMenu`、`TenantSwitcher`、`TenantChoice`、`SimplePage`，以及认证表单 `LoginForm`、`TotpChallenge`、`TotpSetup`、`TotpDisable`；
- 记录取值规则：`cell_text`、`truncate`、`truthy`、`css_color`，表格、详情与仪表盘共用同一套文本化与颜色白名单；
- 主题：`ElementKind` 槽位与默认 class 归属、语义色 `Color`、深色模式 `ThemeMode`。

两层的分界是：组件 runtime 层不认识任何字段或布局类型，`LiveComponent::schema_state()` 返回 `serde_json::Value` 而不是 `Schema`；schema 层只消费 runtime 层的公开 HTML 构建、资产注册和事件类型。

独立 Fly 应用层拥有 `ResourceContract`、`ResourceRoutes`、`ResourceError`、`ResourceErrorKind`、`ResourceFuture`、`ListPage`、`CreatePage`、`EditPage`、`ViewPage`、`RelationPages`、`RecordTarget`、`AfterCreate`、`ACTION_SAVE` 与 `ACTION_DELETE`。它调用 SDUI 的页面外壳、表单、表格和样式，不复制基础组件。

两层都不带组件注册表，扩展点只有公开 trait、公开类型与 builder 宏。写自有字段、布局、entry、列、widget、主题槽位、CSS 与 browser 插件的分步指南见 [`LIVECELL-COMPONENT.md`](LIVECELL-COMPONENT.md)，可运行样例是 `examples/livecell-custom-field`。

kxed 拥有：

- listener、HTTP/WebSocket transport 和 request pipeline；
- plugin start、ready、begin_drain、drain、shutdown、health 和 managed task；
- `RequestContext`、`Identity`、Session、Authentication 和 Authorization；
- connection admission、outbound bounds、Presence、topic、push 和 broadcast；
- runtime shutdown、metrics 和 typed configuration repository。

组件树不直接执行 SQL。业务写操作发生在 page/component event handler，通过应用 service 或 kernel 完成。Admin 阶段再接 ORM，并消费同一套底座。

## 3. 前端合同

组件一次 render 同时生成：

- DOM；
- CSS class；
- Alpine 指令；
- server event 指令。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。HTML 可使用普通 builder 或 `html!`，两者必须保持 text 与 attribute 的上下文 escape。

普通 builder 是 `HtmlAttributes`、`HtmlElement` 和 typed `HtmlXXXX`。`HtmlAttributes` 统一处理全局属性、boolean、`data-*`、`aria-*`、Alpine `x-*`、稳定排序和 attribute escape。属性名在运行期才确定时用 `attr(name, value)`，命中 `id`、`class`、`role`、`tabindex` 这类具名槽位的写进那个槽位而不是额外属性表，同一个属性因此只被写出一次。container 元素只接收 `Html` 子节点，void 元素不提供 child；未单独建模的 container tag 使用 `HtmlElement`。

产品层按职责分为 `schema`、`fields`、`layouts` 和 `actions`。`Closure<T>` 属于 schema 求值内核，不属于某个字段；静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Schema` 保存产品节点而不是预先 render 的 HTML，`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和操作。产品组件组合 `HtmlXXXX`，不把 `.live()`、`.label()`、`.error()` 或 `.action()` 写进 HTML 层。

`LiveComponent::schema_state()` 提供当前 component 的结构化 schema 状态，默认是 `Value::Null`。runtime 层的 `RenderContext` 不认识字段与布局类型，求值产品组件的 `render(component)` 由 schema 层的扩展 trait `SchemaRender` 为它补上，作用域内 `use kxed_livecell_sdui::SchemaRender` 后按 `context.render(...)` 调用。求值时，`ClosureCtx` 同时暴露当前字段的 `name()`、字符串 `state()`、`validation_error(field)`、`viewer()` 和 `operation()`；`get(path)` 可读取 schema state 的直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 直接 render 的 `Direct`，因此 visible、required、label、format 和 action 参数闭包可以基于跨字段状态、身份和本次 render 阶段求值，而不把业务状态放进 Alpine。

```rust,ignore
use kxed_livecell::elements::{HtmlButton, HtmlH1, HtmlSection, ToHtml};
use kxed_livecell_sdui::TextInput;

HtmlSection::new()
    .attr("x-data", "{open:true}")
    .child(HtmlH1::new().child(Html::text("Page A")))
    .child(TextInput::make("name").required().live().render())
    .child(
        HtmlButton::new()
            .r#type("button")
            .data("livecell-click", "save")
            .child(Html::text("Save")),
    )
    .to_html()
```

产品 action 使用结构化 call，不把业务参数拼入 action 名称：

```rust,ignore
Button::make("Load view")
    .action("loadUserView")
    .arguments([
        serde_json::json!(142),
        serde_json::json!({"tableFilters": {"country": {"values": ["us", "ca"]}}}),
    ])
    .metadata(|ctx| serde_json::json!({"operation": format!("{:?}", ctx.operation())}))
```

需要确认或附加字段的操作使用同一 action call，只把开合留在 Alpine：

```rust,ignore
Action::make("deleteUser")
    .label("Delete")
    .arguments([serde_json::json!(142)])
    .modal(
        Modal::make("Delete user")
            .description("This cannot be undone")
            .schema(Schema::new().component(TextInput::make("reason").live())),
    )
```

`Action` 没有 modal 时直接 render 为结构化 call。modal 表单字段写在 `$modal:<action key>` 命名空间下，两个 modal 用同名字段不共用状态，handler 用 `modal_field(key, field)` 读取。面板带 `role="dialog"`、`aria-modal`、`aria-labelledby`、可选 `aria-describedby`、右上角带 `aria-label` 的关闭按钮，以及首尾相接的焦点陷阱；Escape、取消、关闭与 backdrop 都把焦点还给触发按钮。modal 的 open/close 是 Alpine local state，字段仍是 server state；只有匹配该 action 的 `message.completed` hook（browser runtime 同时以 `kxed:message.completed` window event 派发）才关闭默认 modal，失败和 validation 不会被浏览器伪装成成功。默认 Modal 只是可替换产品 UI，第三方仍可用 hook、directive 和 `HtmlXXXX` 实现自己的 overlay。

action 外观由 `ActionChrome` 一次给全：label 与 `hidden_label`、`visible`、`authorize`、`icon` 与 `icon_position`、`tooltip`、`badge` 与 `badge_color`、`keybindings`、`color`、`size`、`variant`、`disabled`、附加 class 与属性、Alpine 指令与 assets。`Button`、`Link`、`Action` 与 `ActionGroup` 都持有它，因此外观与授权只有一套实现；`authorize` 求值为假时整个 action 不渲染，不是渲染成禁用。`ActionGroup` 把一组 action 收进下拉面板或并排渲染。`DeleteAction`、`EditAction`、`ViewAction`、`CreateAction`、`ReplicateAction` 是配好 label、颜色与确认文案的构造函数，不绑定任何持久化语义。

`arguments(...)` 接静态 `Value` 序列，`arguments_with(...)` 接 `Closure<Vec<Value>>`，`metadata(...)` 接 `Closure<Value>`，其中 metadata 只有求值为非空 JSON object 时才输出。Button render 为经过 attribute escape 的 `data-livecell-params` 和 `data-livecell-metadata`；browser 委托层解析后写入 `calls[].params/metadata`。handler 以 `ComponentOperation::Call { params, metadata }` 读取规范结构，事件参数始终视为不可信输入。

`HtmlXXXX` 只建模 tag、全局属性、已实际使用的元素专用属性和子节点。`TextInput`、`Textarea`、`Select`、`Checkbox`、`Radio`、`Toggle`、`Button` 和 `Link` 才拥有字段外壳、默认语义 class 与 Livecell binding。`html!` 继续作为手写 markup 入口，`HtmlXXXX` 不替代它，也不构成新的语言级 DSL。

`ElementKind` 是主题槽位而不是字段类型，也不参与分派：它是一个 newtype，持有一串默认 CSS class 和「是否叠加输入基类」的标记。内置槽位是 `ElementKind::FIELD`、`ElementKind::TEXT_INPUT` 这类关联常量。应用与第三方 crate 用 `ElementKind::new(classes)` 声明容器与装饰槽位，用 `ElementKind::input_control(classes)` 声明输入控件槽位；后者让 `Field::new` 先写入 `ElementKind::INPUT` 的 kxed-input 再写入槽位自身的 class，因此自定义控件与内置 `TEXT_INPUT` 共用同一套输入外观。槽位取值用 `default_classes()` 和 `has_input_base()`。新增槽位不改 schema 层源码，主题只需为新 class 补样式。

自定义字段是普通 Rust 类型，schema 层没有字段注册表。类型持有一个名为 `field` 的 `Field`，在构造函数里用 `Field::new(name, kind)` 拿到全部通用 chrome 状态；render 时用 `Field::bind`、`Field::bind_bool` 或 `Field::prepare` 得到 `PreparedField`，把 `control_attributes()` 套到真实控件元素上，再交给 `PreparedField::wrap(control, chrome, extra_class)` 补上 wrapper、label、hint、helper、error 与 assets。`kxed_livecell_sdui::schema::field_api::field_builders!(MyField)` 一次生成与内置字段一致的链式 builder，覆盖 label、helper_text、hint、error、required、disabled、readonly、placeholder、prefix/suffix、live、debounce、visible、inline、alpine、class、extra_attribute、style、script、sensitive，以及校验（`rule`、`rules`、`validation_attribute`、`validation_message`、`mark_as_required`）、状态钩子（`format_state_using`、`after_state_hydrated`、`dehydrate_state_using`、`saved`、`trim`、`strip_characters`、`transform`）与排版（`autofocus`、`hidden`、`tooltip`、`column_span[_sm|_md|_lg]`、`copyable`、八个内容槽）；只需要其中一组时用 `field_class_builders!`、`field_input_attribute_builders!`、`field_live_builders!`、`field_visibility_builders!`、`field_alpine_builders!` 或 `field_asset_builders!`，不持有 `Field` 的布局与动作组件用 `component_asset_builders!(assets)`。最后 `impl SchemaComponent for MyField` 让它直接进入 `Schema`、`Section`、`Grid`、`Tabs` 和 `Repeater`，与内置字段同层组合。

```rust,ignore
const RATING_STAR: ElementKind = ElementKind::input_control("demo-rating-star");

impl SchemaComponent for Rating {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, selected) = self.field.bind(&self.value, context);
        prepared.wrap(stars(&prepared, &selected), FieldChrome::Group, None)
    }
}

field_builders!(Rating);
```

`examples/livecell-custom-field` 是这条扩展路径的可运行证据：`Rating` 星级评分字段完全定义在 example crate 内，只依赖 facade 的 `livecell-sdui` feature，声明 `demo-rating` 与 `demo-rating-star` 两个自有槽位并附带自己的 CSS 文件，与内置 `TextInput` 一起放进同一个 `Section`。

`Style` 与 `Script` 共用 `AssetSource::File`、`Inline`、`Remote`。`file:` 只接受相对调用方 crate 根的字符串字面量，宏展开为 `include_str!`，所以 rust-analyzer 可跳文件且缺文件会编译失败；不允许运行时磁盘路径。可维护的 CSS/TypeScript 一律放文件，inline 只用于少量覆盖。Layout 先输出全部 Style，再输出 Script，并按 file content hash、inline content hash 或 remote URL 去重。

首屏资产标签带稳定的 `data-kxed-asset` key。导航响应在顶层 `assets` 中传递结构化 descriptor，File 使用相对 Livecell endpoint 的 content-hash URL，Inline 传正文，Remote 传 URL；browser asset registry 在 morph 前安装并复用已有 key。动态导航只能新增 Application script；首屏未加载的 BeforeAlpine 或 Alpine script 会拒绝该响应，因为 Alpine 启动后已无法满足插件先于 core 注册的顺序合同。

浏览器 runtime 以 TypeScript 维护，由 Vite+ library packaging 从唯一的 `browser/index.ts` 生成 ES2017 IIFE 和 source map，只有这一条产物链。runtime 不发布类型声明：接入点是页面里的 `window.$kxed`，第三方用普通脚本注册插件，不安装 npm 包。TypeScript 只用于内部实现，类型归属各自的模块，`protocol/` 只保留通信数据合同。源码按 `assets/`、`client/`、`protocol/`、`transports/`、`dom/` 和 `extensions/` 分责，目录 barrel 统一使用 `index.ts`。`PageSession` 编排页面状态，`KxedClient` 是 `$kxed` facade，GET、QUERY、POST 和 WebSocket adapter 分别拥有自己的运输行为。第三方脚本通过全局 `$kxed` 和 lifecycle event 接入，不存在独立 SDK bundle，也不能 import 第二份 runtime。Layout 只加载打包后的一个 `runtime.js`。Alpine 与 Morph 使用钉版本（`ALPINE_VERSION` 为 `3.14.1`）、已提交到 `assets/vendor/alpine-morph.min.js` 和 `assets/vendor/alpine.min.js` 的官方 IIFE，不从 npm import，也不打进 runtime bundle；页面顺序固定为 Morph -> Alpine -> runtime。

browser toolchain 统一使用 `vp run bundle`、`vp test` 和 `vp check`。bundle task 对 browser source、配置、lockfile、`runtime.js` 和 source map 做 Vite Task 缓存；一次 `vp pack` 只产生页面 IIFE，不生成也不发布类型声明；`vp test` 使用 Vite+ 内置 Vitest；`vp check` 执行 Oxfmt 和 Oxlint，Oxfmt 使用 `printWidth = 320`。`vite.config.ts` 的 pack 段固定 `dts: false`、`clean: false`、`hash: false`，不设 `globalName`，`outDir` 是与 vendor IIFE 和主题 CSS 共用的 `assets/`；类型检查用该目录唯一的 `tsconfig.json` 执行 `tsc --noEmit`，不产出任何 `.d.ts`。

浏览器公开 API 统一为 `window.$kxed`，同时注册 Alpine magic `$kxed`、`$get`、`$set` 与 `$theme`。`$get(path)` 与 `$set(path, value)` 读写 field store 且不发请求；`$theme` 是深色模式开关，`$theme.mode` 是当前档位（`system`、`light` 或 `dark`），`$theme.resolved` 是生效配色，`$theme.set(mode)` 与 `$theme.toggle()` 改档位并写 localStorage，档位变化以 `kxed:theme.changed` window 事件广播。同一个对象也挂在 `window.$kxed.theme` 上，不用 Alpine 的页面走它。业务 HTML 可调用并等待 `$kxed.send("save")` 或 `$kxed.navigate("/next")`，也可用 `$kxed.request.get/query/post/websocket/call/update/batch/upload` 表达运输策略、结构化操作和文件上传；Promise 返回首个 `value`、完整 `returns` 和响应 `revision`，不能构造 transport envelope。服务端 terminal command error 会在先应用 authoritative revision、assets 和 morph 后拒绝 Promise，并以 `KxedCommandError` 暴露 `code`、`operationIndex`、`target`、`returns` 和 `revision`。第三方用 `$kxed.use(plugin)` 幂等安装有名称的 plugin，并在 disposer 或 runtime drop 时释放资源；plugin 通过带 priority 的 `hook`、`directive` 和 `effect` 扩展文档行为，所有 core hook 永远先于 extension hook。核心 runtime 只负责通信、委托交互、loading、history 和通用 effect application；`notify`、realtime、broadcast 和具体 UI 由独立 server capability 或 `script!(file:)` 扩展接入，不能把产品 UI 分支写回核心 `applyEffect`。

本地交互只使用 Alpine.js。纯 UI 状态，例如菜单开合，保存在 Alpine；可分享、可回退、可粘贴的状态进 URL，包括筛选、排序、页码、tab 与 id；一次性且不可分享的状态留在 server component，包括表单未提交值、validation 与 wizard 步骤；身份来自经过认证的 request 或 WebSocket upgrade；realtime subscription 在 mount 建立，在显式 drop 或 resume TTL 过期时释放。

浏览器不使用 WASM、React、Vue、Leptos hydration 或 Dioxus VDOM。Layout 集中注入 Alpine、CSS 和 Livecell runtime，component 不拥有独立 JS 工程。

### 3.1 表格

`Table` 是 schema 层的列表组件，把一页记录写成 `<table>`。它由三部分组成：`TableState` 持有查询、上一次成功取回的一页记录与加载状态；`RecordSource` 是取数的唯一入口；`TableColumn` 决定每一列渲染成什么。取数只发生在 `mount` 与 `event`，`render` 是同步的，只把已经取回的记录写成 HTML。

表格状态是上一段状态归属规则的直接应用：搜索词、排序、页码、每页条数与筛选全部进 URL，`TableState` 不从进程内存恢复任何一维。三条入口都接同一份状态。

```rust,ignore
fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
    let path = context.path().to_string();
    let query = context.query().map(str::to_string);
    self.table.from_location(&path, query.as_deref());
    Box::pin(async move {
        self.table.load().await;
        Ok(())
    })
}

fn event<'a>(&'a mut self, event: ComponentEvent, context: &'a mut EventContext<'_>) -> ComponentFuture<'a> {
    Box::pin(async move {
        if self.table.handle_event(&event).await == TableEvent::Reload {
            self.table.sync_url(context);
        }
        Ok(())
    })
}
```

`TableState::apply_event` 按表名精确匹配后返回三态：`Ignored` 表示目标不属于本表，调用方必须原样放行给其他组件；`Unchanged` 表示已应用但查询没变；`Reload` 表示查询变了。`handle_event` 在 `Reload` 时顺带取数，`sync_url` 走 `EventContext::navigate`：新地址上重新 mount 一次，旧 page 随即释放，因此浏览器回退、粘贴链接与换进程重挂都落回同一页。一页放多张表时，`users` 的翻页不会落到 `users_archive` 上。

数据源只有「按查询取一页记录」一个语义，没有查询构造器、关系或迁移概念，SQL、HTTP、缓存与内存集合都能实现它：

```rust,ignore
impl RecordSource for Users {
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a> {
        Box::pin(async move {
            let (rows, total) = self
                .repository
                .page(query.offset(), query.per_page(), query.search(), query.sort())
                .await
                .map_err(|error| RecordError::new(error.to_string()))?;
            let records = rows.into_iter().enumerate().map(|(index, row)| Record::keyed(row, "id", index));
            Ok(RecordPage::new(records).with_total(total))
        })
    }
}
```

`record_loader(...)` 把产品手里已有的异步查询函数直接包成数据源，不必写 trait impl。`Record::keyed` 从指定字段取行身份，字段缺席时回落到行序号；行 key 进入 `data-livecell-key`，morph 因此能按行复用 DOM。`RecordPage::with_total` 给出总数才渲染页码条，只给 `with_more` 时退化成上一页/下一页。

`TableQuery::new().cursor_pagination()` 选择游标分页，标准页码分页仍为默认模式。数据源从 `query.cursor()` 读取不透明边界，并用 `RecordPage::with_cursors(previous, next)` 返回前后游标；第一页也必须返回此标记，即使两端都为空。`TableState` 拒绝查询模式与返回模式不一致的数据源，避免把游标误当成 offset。游标模式只显示上一页与下一页，不显示页码和总页数。`previous_url`、`next_url` 可直接用于自定义导航。

搜索、筛选、排序、分组和每页条数变化会清空游标，列显隐不改变边界。`MemoryRecords` 支持按分组、排序和唯一记录键翻页；游标模式要求每行都有唯一的标量键，不允许按行序号补键。Fly 的可选 SeaORM 服务按完整主键补齐排序，支持复合主键、混合升降序和可空排序列；升序空值在前，降序空值在后。每次只查询 `per_page + 1` 行来判断下一页，不执行总数统计或 offset 扫描。

游标只是查询边界，不是授权凭证，也不提供加密。内存和 SeaORM 游标包含查询条件及排序值，限制为 16 KiB，解析失败或查询不匹配时拒绝加载。数据源仍必须在每次加载时应用可信 scope。删除边界记录不会使下一页失效，但并发修改排序字段可能移动记录；游标不提供跨请求的数据快照保证。自定义 service 可以使用自己的 token 格式。

`load` 遇到可重试错误时保留上一页记录并额外渲染一行 `role="alert"` 的错误。`RecordError::permanent` 包含权限拒绝，表格会清空记录、总数、分组和选中集合，即使启用了 `keep_selection_on_reload`。后续成功加载可以恢复记录，但只有新的选择事件才能恢复选中集合。

每张表以表名为前缀独占一组 URL 键：

| 键 | 含义 |
| --- | --- |
| `<表>_search` | 搜索词 |
| `<表>_sort` | 排序列，空串表示不排序 |
| `<表>_dir` | `asc` 或 `desc`，缺省 `asc` |
| `<表>_page` | 1-based 页码，`TableQuery::offset()` 给出 0-based 偏移 |
| `<表>_cursor` | 不透明游标；空串表示游标模式的第一页，优先于同表页码 |
| `<表>_per_page` | 每页条数，夹在 `1..=MAX_PER_PAGE` |
| `<表>_f_<名>` | 一维筛选，空串表示清除 |
| `<表>_s_<列>` | 单列搜索词 |
| `<表>_group` | 分组列，空串表示不分组 |
| `<表>_group_dir` | 分组方向，`asc` 或 `desc` |
| `<表>_cols` | 可见列名，逗号分隔 |

普通查询键等于 `with_defaults` 时不写进 URL；游标模式保留 `<表>_cursor=` 来标识第一页。筛选值按同名默认值的 JSON 形状回解：bool、数字、逗号分隔的数组与 JSON object；没有默认形状时按字符串收下，解不出目标形状时清掉这一维而不是塞进一个错类型。其他表的键与未知键原样保留，重复键取最后一个。

表格控件写在 `field:$table.<表>.<键>` 命名空间下：`search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`f_<名>`、`s_<列>`、`group`、`group_dir`、`cols` 与 `selected`。`page` 和 `cursor` 事件只在对应分页模式下生效。拖拽重排是动作而不是字段，wire 目标是 `$table.<表>.$reorder`，`TableState::reorder` 把它解回 `TableReorder`。`field:` 前缀让一条更新既写进 field store 又送到组件 `event`，浏览器的 restore 回放因此带着表格状态一起回来。工具条里的筛选控件用 `TableState::filter_path` 取名字。行内编辑列绑定到 `$table.<表>.$edit.<列>:<行 key>`，列名与行 key 都做转义，`TableState::edit` 把事件解回 `TableEdit { column, key, value }`。

`selectable()` 给每行加选择框、给表头加整页选择按钮。选中集合是当前页 key 的数组，只活在 field store 的 `$table.<表>.selected` 里，既不进 URL 也不改变查询，因此一次能选中的上限就是 `MAX_PER_PAGE`（100），跨页全选不在合同内。`bulk_actions` 的求值根是合成记录 `{"selected": [...], "count": n}`，`row_actions` 的求值根是整条记录。翻页、排序与筛选都会导航到新地址，旧 page 连同选中集合一起释放。

查询一变，选中集合当场失效：`selection_stale` 置位后 `TableState::selected` 返回空集合，批量动作因此不会作用到已经不在结果集里的记录上。这与 Filament 的 `deselectAllRecordsWhenFiltered` 默认开启一致，需要保留时写 `TableState::keep_selection_on_reload`。组件写不了 runtime 持有的 field store，清空只在服务端表达；用户下一次勾选带回完整数组即自愈。

筛选器是 `TableFilter` 实现。内置四种：`SelectFilter`（单选或多选）、`TernaryFilter`（是/否/全部）、`DateRangeFilter`（一维展开成 `<键>_from` 与 `<键>_to` 两个键）与 `CustomFilter`（任意 `Schema`）。它们渲染进折叠的筛选面板，已生效的维度另外渲染一条指示带与清除链接。同一个筛选值经 URL 与经 wire 回传解出同一种 JSON 形状，回解规则以 `TableState::defaults` 里该维的默认值为准。

汇总与分组由数据源提供，渲染层只负责插行：`RecordPage::with_summaries` 给整表汇总，`RecordGroup` 给一段连续行的组头与组汇总。列用 `summarize()`、`summarize_using(...)` 与 `summary_label(...)` 声明怎么渲染这个值，翻页因此不改变汇总。列显隐用 `toggleable()` 与 `toggleable_hidden()`，可见列写进 `<表>_cols`。`width` 与 `align` 各写一条声明，同时设置时两条都在 `style` 里。

`MemoryRecords` 把整份数据放在进程内存里，适合示例、测试与小数据集。它是数据的一份进程本地副本，不是共享存储：换进程重挂后 `TableState` 会从 URL 重建出同一个查询，但新进程读到的是自己那一份数据，原进程内发生过的写入不恢复。要在 N>1 下拿回同一批记录，`RecordSource` 必须读全集群可读的存储。

列是普通类型。内置列覆盖文本、图标、图片、颜色与四种行内编辑控件；第三方列只需持有一个 `Column` 并实现 `TableColumn` 的 `column()` 与 `cell()`，就能与内置列混排并声明自己的 `ElementKind` 槽位。`column_builders!`、`column_link_builders!` 与 `column_edit_builders!` 一次生成与内置列一致的链式 builder。列名是记录内的点分路径，`team.name` 直接取嵌套字段；排序键默认等于列名，`sortable_by` 可以指定另一个。`TextColumn::html` 是唯一的 trusted HTML 逃生口，其余路径一律 escape，`url` 与 `ImageColumn::src` 经 `safe_href` 白名单。

`examples/livecell-foundation` 的 `/users` 是可运行证据：内存数据源、从 query 恢复的查询、事件应用后导航，以及排序、分页、筛选面板、列显隐、分组、汇总行、行选择、批量归档与行动作。

### 3.2 只读详情与仪表盘

`Infolist` 把一条记录写成 `<dl>` 只读详情，`Widgets` 把一组卡片铺成仪表盘栅格。两者与 `Table` 同层，都是普通 `SchemaComponent`，用 `context.render(...)` 求值。

三条边界对两者同时成立：

1. 不取数。记录与数值由调用方在 `mount` 或 `event` 里取好后传进来，`render` 是同步的，组件内没有 `RecordSource` 这类取数入口。
2. 不轮询。刷新走既有的用户动作或 realtime 推送，组件不注册定时器，也不产生自己的事件。
3. 图表在服务端渲染成 inline SVG。坐标全部由 `Bounds` 与 `Plot` 算好写进属性，浏览器不参与绘制，页面因此不需要第二套 JS bundle，morph 能直接替换整段 SVG。

`Infolist::make` 收一条 `Value` 或一个算出记录的闭包，渲染时求值根换成这条记录，entry 的取值路径因此相对记录本身：`customer.team.name` 一路下钻，缺失路径与 JSON `null` 都落到 entry 自己的 placeholder，`false` 与 `0` 仍然显示。内置 entry 覆盖文本、图标、图片、颜色、布尔、地址、代码、键值对、数组与对象数组：`ListEntry` 把数组展开成一串 badge 并按 `limit` 折成 `+N`，`RepeatableEntry` 给对象数组的每一项嵌套一个子 `<dl>`，子 entry 以该项为求值根，`KeyValuesEntry` 把对象写成键值表，`BooleanEntry` 按真假换图标、颜色与文字，`UrlEntry` 渲染成链接，`CodeEntry` 渲染成 `<pre><code>`。`Split` 把 entry 与任意 `SchemaComponent` 按权重排成一行。`TextEntry::limit` 按 char 计数截断，多字节字符不会被切成半个码位。取值一律经 `Html::text` 转义，颜色走 `css_color` 白名单，图片地址走 `safe_href` 白名单，被拒的取值退回纯文本或占位。

```rust,ignore
use kxed_livecell_sdui::{Infolist, ListEntry, RepeatableEntry, TextEntry};

Infolist::make(record.clone())
    .entry(TextEntry::make("id").label("Order").copyable())
    .entry(TextEntry::make("customer.team.name").label("Team"))
    .entry(TextEntry::make("note").placeholder("no note"))
    .entry(ListEntry::make("tags").limit(3))
    .entry(
        RepeatableEntry::make("lines")
            .entry(TextEntry::make("sku").inline())
            .entry(TextEntry::make("qty").label("Quantity").inline()),
    )
```

entry 通用装饰由 `Entry` 一次给全：`tooltip`、`url` 与 `open_in_new_tab`、`align`、`hidden_label`、`default`、`column_span[_sm|_md|_lg]`、`copyable`、`size`、`weight`、`color`、`icon` 与 `icon_position`、`badge`，以及与字段同形的八个内容槽。`default` 与 `placeholder` 的分工是：`default` 参与格式化、截断与 badge，`placeholder` 只是空值占位。

自定义 entry 只需持有一个 `Entry` 并实现 `InfolistEntry` 的 `entry()` 与 `value()`，就能与内置 entry 混排；`entry_builders!` 一次生成全套链式 builder，`entry_common_builders!` 是不含 `icon` 与 `color` 的变体，供 `IconEntry`、`ColorEntry` 这类把两者当作取值映射的 entry 使用。`Entry::new` 的第二个参数是这个 entry 自己的 `ElementKind` 槽位。`TextEntry::trusted_html` 是唯一的 raw HTML 逃生口，调用方必须自己清洗，且它不与 `limit`、`prefix`、`suffix` 组合。

`Widgets` 是卡片容器，列数由容器宽度决定，卡片只用 `column_span` 表达自己想占几列，页面不声明断点。`WidgetChrome` 拥有 heading、description、footer、跨度与可见性，所有卡片共用同一套外壳。`StatWidget` 铺一组 `Stat` 数字块，每块可带描述、图标、语义色与一条 sparkline；`ChartWidget` 支持 `Bar`、`Line`、`Area`、`Doughnut` 四种图形，`labels` 给 x 轴刻度（超过 8 个按等距抽稀），`legend(false)` 关掉图例，没有任何有限取值时渲染 `empty_message` 而不是一张空 SVG。非有限与超量级取值不参与定界，写进属性的坐标一律经 `svg_number` 夹成有限小数，`NaN` 与 `Infinity` 不会进入 `viewBox`、`points` 或 `d`。

```rust,ignore
use kxed_livecell_sdui::{ChartKind, ChartSeries, ChartWidget, Color, Stat, StatWidget, Widgets};

Widgets::new()
    .widget(
        StatWidget::make()
            .heading("Order summary")
            .column_span(2u8)
            .stat(Stat::make("Revenue", "$ 1380.00").color(Color::Success).chart(trend.to_vec())),
    )
    .widget(
        ChartWidget::make(ChartKind::Line)
            .heading("Revenue trend")
            .labels(["D1", "D2", "D3"])
            .series(ChartSeries::new("Revenue", trend.to_vec()).color(Color::Primary)),
    )
```

自定义 widget 持有一个 `WidgetChrome` 并实现 `Widget` 的 `chrome()` 与 `body()`，`widget_chrome_builders!` 生成与内置 widget 一致的外壳 builder。序列颜色只接受 `Color` 语义色或过 `css_color` 白名单的字符串，被拒时退回按序号取色，记录内容不会写进 inline style。

`examples/livecell-foundation` 的 `/detail` 是可运行证据：一个 Infolist 渲染嵌套路径、数组与对象数组，一组 Widget 含统计卡加 `Bar` 与 `Line` 两种图表，刷新按钮换一段取值后由 morph 替换 SVG。tooltip、`column_span` 与 `default` 也在这一页上。

### 3.3 校验与提交面

一条 `Rule` 同时回答三件事：映射成哪些 HTML 约束属性、服务端怎么判定、失败说什么。规则写在字段旁边，浏览器提示与服务端结论因此不会分叉。

```rust,ignore
TextInput::make("email")
    .label("Email")
    .rule(Rule::required())
    .rule(Rule::email())
    .live()
```

内置规则共 28 条：`required`、`required_if`、`required_unless`、`min_length`、`max_length`、`size`、`min_value`、`max_value`、`between`、`multiple_of`、`email`、`url`、`regex`、`alpha`、`alpha_num`、`alpha_dash`、`numeric`、`integer`、`starts_with`、`ends_with`、`in_values`、`not_in`、`confirmed`、`same`、`different`、`accepted`、`declined`，以及 `custom` 与 `custom_with_key`。

映射到控件的属性只有 `minlength`、`maxlength`、`min`、`max`、`pattern`、`step` 与 `inputmode`。`required` 与 `aria-required` 由 `requires_value(ctx)` 单独判定，因此 `required_if` 这类条件规则也能在 render 时点亮必填。`type` 不由规则写入：同一条规则可能挂在 textarea 或 select 上，改 `type` 会毁掉控件。组件自己声明的同名属性只在规则没有声明时才写默认值，`NumberInput` 因此不会用 `step="any"` 盖掉 `Rule::integer()` 的 `step="1"`。

空值只触发 `required` 家族、`accepted`、`declined` 与 `custom`；其余规则对空值放行，可选字段留空不会误报格式错误。空值判定是缺席、`null`、只含空白的字符串、空数组与空对象，`false` 与 `0` 不算空。

文案默认是简体中文并带 `:attribute` 占位。占位取 `validation_attribute`，缺省取 label，再缺省取字段名。整条覆盖用 `Rule::message(...)`，按规则 key 覆盖用 `Field::validation_message(key, ...)`，key 就是 `Rule::key()` 的返回值。

`Rule::regex(pattern, description)` 实现的是 HTML `pattern` 属性语义的整串匹配，支持字面量、`.`、字符类与范围、`\d \D \w \W \s \S`、`(...)` 与 `(?:...)` 分组、选择 `|`，以及 `* + ? {n} {n,} {n,m}` 与懒惰后缀。lookahead、lookbehind、反向引用与 `\b` 不在支持范围内，遇到它们一律判不通过。三条 fail-closed 上限是 pattern 最长 512 字符、被判定文本最长 4096 字符、单次匹配最多 20 万步；解析失败或超预算同样判不通过。`alpha`、`alpha_num`、`alpha_dash` 与 HTML `pattern` 共用同一份匹配器，两侧结论一致。

批量入口是 `Validator`。handler 在写库之前把一组字段与当前 field store 交给它：

```rust,ignore
if !contact::validator().report(&self.form, context) {
    return Ok(());
}
```

`report` 产出与 `ClosureCtx::validation_error` 同形的 `BTreeMap<String, Vec<String>>`，逐条写进 `EventContext::invalidate`，与手写 `invalidate` 走同一条回传通道。只要结果不要副作用时用 `run`、`run_as`、`run_in` 或 `is_valid`。

提交面由 `Dehydrate` 与 `Dehydrator` 表达。声明式管线先跑 `trim`、`strip_characters`、`transform`，作者闭包 `dehydrate_state_using` 后跑且能从 `ctx.state()` 读到管线结果。`Dehydrator` 逐字段改写而不是重建 store，因此 table state 这类非字段条目原样保留；被排除的字段整条路径消失，数组下标越界时直接放弃而不替 store 扩容。

`format_state_using` 与 `after_state_hydrated` 是水合钩子。取值路径固定为 raw -> `after_state_hydrated` -> state，再 state -> `format_state` -> 渲染文本，无论值来自 field store 还是 `value(...)` 声明的 default 都生效。`bind_bool` 同样跑状态钩子，但 checkbox 没有展示文本，`format_state` 在这条路径上没有落点。

`required` 与星号是两件事：`required` 决定 HTML `required` 与判定，`mark_as_required` 只决定 label 星号。`mark_as_required` 未显式设置时跟随解析后的必填状态，全员必填的表单因此可以整体关掉星号。

三条服务端边界必须记住：

- disabled 字段不带 `data-livecell-restore`，并且 `Field::dehydrated` 默认返回 `None`。浏览器只按 `value != defaultValue` 判脏，devtools 去掉 `disabled` 属性再改值就能写进 field store，因此服务端一侧必须自己排除。需要保留提交时显式写 `.saved(true)`。
- 表格的选中集合在查询变化时失效。`TableState::apply_event` 判定结果集变化后置位 `selection_stale`，`TableState::selected` 与 `wire::selected` 在此期间返回空集合，批量动作不会作用到已经不在结果集里的记录上。这与 Filament 的 `deselectAllRecordsWhenFiltered` 默认开启一致，关闭开关是 `TableState::keep_selection_on_reload`。用户下一次勾选带回完整数组即自愈，`from_query_string` 也会复位该标志。
- modal 表单字段写在 `$modal:<action key>` 命名空间下。作用域是单个路径段（key 经转义），数字 key 因此不会被 store 当成数组下标而扩容；两个 modal 用同名字段不会共用一份状态，页面级同名字段也不受影响。handler 用 `modal_field(key, field)` 拼 store 路径，`Action::resolved_key(ctx)` 交出 key。

`examples/livecell-foundation` 的 `/a` 是可运行证据：一组带规则的字段、保存时的批量校验、提交面上的 `trim` 与小写归一，以及一个被排除在提交面之外的 disabled 字段。

### 3.4 编辑器字段

`RichText`、`CodeEditor` 与 `MarkdownEditor` 是三个编辑器字段。三者的字段值都是纯字符串，走与其他字段完全相同的 field store、校验与提交面，没有第二套状态通道。

浏览器库按字段挂载。`plugins/livecell/sdui/assets/vendor/` 内 vendor 了 Trix 2.1.19 的 UMD 产物、Prism 1.30.0 的 core 与七份语言 component，来源与 SHA-256 记在同目录的 `README.md`。它们由字段自己的 `script!(file:)` 随 `Html` 上浮。页面没有用到对应字段就一个字节都不下载，它们也不进 `runtime.js` bundle。Prism 的 core 必挂且排在 language component 之前。

仓库不 vendor Trix 官方的 `trix.css`。它有 469 行，超过 code-shape 的 350 行上限，而 Trix 的编辑能力不依赖它。工具栏与正文排版在 `assets/richtext.css` 里用 `--kxed-*` 变量重写。

```rust,ignore
use kxed_livecell_sdui::{CodeEditor, CodeLanguage, MarkdownEditor, RichText, RichTextTool};

RichText::make("body").label("Body").toolbar(&[RichTextTool::Bold, RichTextTool::Italic, RichTextTool::Link])
CodeEditor::make("config").language(CodeLanguage::Toml).line_numbers().rows(20u16)
MarkdownEditor::make("readme").label("Readme").rows(16u16)
```

`RichText` 渲染成 `.kxed-rich-text-editor` 容器，里面依次是承载值的 hidden input、`<trix-toolbar>` 与 `<trix-editor>`。wire 属性只挂在 hidden input 上，因为 browser runtime 的取值、防抖与 restore 只认 input、select、textarea 三种元素。回传由容器上的 `x-on:trix-change` 向 hidden input 派发一个冒泡的 `input` 事件完成。runtime 委托原生事件，`trix-change` 这样的自定义事件需要先转换成原生 `input`。`RichTextTool` 覆盖十三个工具，默认值等于 Trix 默认工具栏去掉附件按钮。

`CodeEditor` 把 `<pre class="kxed-code-editor-highlight"><code>` 与 `<textarea>` 叠在同一个网格区域，可选的行号列占第一列。`CodeLanguage` 覆盖 core 自带的 markup、css、clike、javascript，以及各带一份 component 的 rust、json、bash、sql、python、yaml、toml。默认值 `PlainText` 输出 `language-none`。语言是构造期取值而不是 `Closure`，因为 component 脚本必须在渲染前登记进字段资产。Tab 插入一级缩进且不跳焦点，Shift+Tab 退一级。行首没有缩进可退时不拦截默认行为，键盘焦点不会被困住。

`MarkdownEditor` 的预览在服务端渲染，浏览器不加载任何 Markdown 库。`.kxed-markdown-wrap` 依次放工具栏、`<textarea>` 与预览区，字段默认带 `LiveBinding::input().debounce(400)`，预览随既有 livecell 往返重渲染。转换基于 pulldown-cmark，开启 tables、strikethrough、task lists 与 footnotes 四个扩展。`markdown_to_html` 与 `markdown_body` 也可以脱离字段单独用于只读展示。

三条安全边界：

1. Trix 产出的是浏览器来的 HTML，属于不可信输入。字段只把值写进 hidden input 的 `value` 属性并按属性规则转义，`<trix-editor>` 永远渲染成空元素。框架不提供把这个值当 trusted HTML 回写页面的方法，直接回写就是存储型 XSS；要展示富文本的产品必须自己在 service 层清洗。
2. Markdown 不透传原始 HTML。`Event::Html` 整类丢弃，源文本里的 `<script>` 因此不会到达页面。链接与图片只放行 `http`、`https`、`mailto` 与无 scheme 的相对路径，`javascript:` 与 `data:` 连同承载它们的标签一起丢掉；判定前先剥掉空白与控制字符，认不出的 scheme 按拒绝处理。
3. 代码高亮是客户端行为，首屏 `<code>` 是转义后的纯文本。浏览器只写 `textContent` 不写 `innerHTML`，代码里的 `<script>` 与 `<img onerror>` 始终是文本节点。morph 会把 token 元素换回纯文本，字段附带的脚本因此监听 `kxed:morph.updated` 重新上色。重新上色派发的 `input` 事件不冒泡，否则它会与 document 上的 model 监听互相触发成环。

两条使用约束：`RichText` 不要配 `.live()`，服务端 patch 触发的 morph 会重建 `<trix-editor>` 的内容；Trix 的附件上传不在合同内，产品侧不要暴露拖拽或粘贴图片入口。

### 3.5 资产交付的三层来源

资产按 local path > binary 解析。`livecell.assets` 的三个键互相独立，都不设时行为与内嵌资产完全一致。

| 键 | 作用 |
| --- | --- |
| `livecell.assets.local_dir` | 本地覆盖目录。按已注册资产的 logical path 找同名文件，命中就用磁盘那一份，运维不重新编译 binary 就能替换主题 |
| `livecell.assets.publish_dir` | 导出目录。把当前生效的资产写成 `<hash>/<public path>`，供 nginx 或 CDN 直接服务，请求不再穿过应用进程 |
| `livecell.assets.base_url` | 引用前缀。设置后 Layout 的 `<link>` 与 `<script>` 指向它 |

三个键都用空串表示未设置。环境变量只能提供字符串，用 `null` 表达「不设」会让同一个键在文件与环境变量两条来源下写法不一致。

hash 按实际生效的内容算。覆盖生效后 `content_hash` 用磁盘那一份重算，descriptor URL、导出文件名与 `Assets::file()` 查找一起跟着变。换了本地文件 URL 就变，CDN 与浏览器的旧缓存自然失效，`immutable` 缓存头因此仍然安全。

读盘只在进程启动时发生一次。页面里写死的 hash 与后续资产请求同源，改了本地文件必须重启进程才生效。

本地覆盖目录必须全集群一致。每个进程只读自己机器上的那一份，内容不同的节点会算出不同的 hash。浏览器被负载均衡切到新节点后，会拿旧节点给的 URL 去请求，结果是 404。

`base_url` 只改写 Layout 自己注册并导出的资产。渲染期由组件带进来的动态资产没有进 `publish_dir`，继续走 `/_livecell/assets/` fallback 路由，该路由完整保留。

导出用同目录临时文件加 `fs::rename`，多进程写同一份内容因此幂等。旧 hash 目录不清理：滚动发布期间已经发出去的页面仍然引用旧 URL，删掉会让它们在下一次资产请求上直接 404。

路径安全 fail-closed。只有已注册资产的 logical path 参与磁盘拼接，逐段拒绝空段、`.`、`..`、`\`、`:`、NUL 与非普通路径分量。命中不安全路径时拒绝整次覆盖或导出，不跳过那一条继续。浏览器请求路径从头到尾不参与磁盘拼接。

`base_url` 只接受站内绝对路径或 http/https 绝对 URL。`//` 开头、其他 scheme、`..`、query、fragment、空白、控制字符与 HTML 定界符一律拒绝。目录不存在、不是目录、不可读或内容非 UTF-8 都在启动期给出明确错误，不静默降级。错误信息只说明规则，不回显运维配置的取值。

### 3.6 Panel 层

SDUI 提供面板的三段式布局、导航树与仪表盘组件，Fly 提供 Resource 页面。两层都使用既有的 LiveComponent 生命周期。

#### 三条地基

第一条是页面文案。`LiveComponent` 的 `title()`、`heading()` 与 `subheading()` 默认返回 `None`，`PageChrome::capture` 在 mount 之后抓一次，`title_or(fallback)` 在组件没有声明标题时回落到请求路径。本机首屏与 N>1 转发渲染走同一条取值，同一页在两条路径上标题一致。

第二条是 `Document`。除了必需的 `main`，它接受 `sidebar`、`topbar` 与 `breadcrumb` 三个可选具名 slot。`set_body_attribute` 往 `<body>` 写属性，属性名经同一套校验挡住能撑破标签的取值。重名 slot 直接报 `DocumentError::DuplicateSlot`：两个 `main` 会渲染出两份 `data-livecell-page`，browser runtime 只会挂到其中一个上。

深色模式的首屏属性由 `<head>` 末尾的内联脚本写入，早于首次绘制，因此不闪白。属性名是 `THEME_ATTRIBUTE`（`data-kxed-theme`），存储键是 `THEME_STORAGE_KEY`（`kxed-theme`）。写入的是偏好值本身，取值为 `system`、`light` 或 `dark`，不是解析后的配色。runtime 加载后用同样的规则重写同一个属性。

第三条是 `ViewerProfile` SPI。`Viewer` 只带 subject 与 tenant。面板需要的显示名、头像、角色与租户列表由宿主用 `install_viewer_profile_source` 注入一次，`Viewer::profile()` 是取值入口。未注入时返回全空的 `ViewerProfile`，页面照常渲染。注入是进程级的，一个进程只能装一次。`UserMenu::from_profile` 与 `TenantSwitcher::from_profile` 直接消费它。

#### 布局与导航

`PanelLayout` 渲染 sidebar、topbar 与 content 三段。内容最大宽度是 `ContentWidth` newtype，内置 `Narrow`、`Normal`、`Wide`、`Full` 四档，`custom(name, max)` 可以再加。它输出一个 `--kxed-content-max` 变量加一个 `data-kxed-content` 档位属性，不引入 utility 刻度。

sidebar 折叠态写在 `data-kxed-sidebar` 上。服务端先写默认值，Alpine 接管后改同一个属性，首帧因此不闪。折叠偏好存 localStorage，键是 `PanelLayout::SIDEBAR_STORAGE_KEY`，不回传服务端。`topbar_start`、`topbar_end`、`sidebar_header`、`sidebar_footer` 与 `header_action` 五个插槽收 `Closure<Html>`。

导航必须在 mount 里预先算好可见树。授权裁决是异步的，`render` 是同步的，两者不能在同一个调用里完成：

```rust,ignore
fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
    let path = context.path().to_string();
    let viewer = context.viewer().clone();
    Box::pin(async move {
        self.navigation = navigation().resolve(self.access.as_ref(), &viewer, &path).await;
        Ok(())
    })
}
```

`Navigation` 只是声明：分组、条目、图标、徽标、排序、激活判定与可见性。`Navigation::resolve` 一次算出 `ResolvedNavigation`，按 parent 重新嵌套、按 sort 稳定排序、逐条裁决、标好激活分支并丢掉空分组。父条目被拒时整棵子树消失。`render` 只读这棵已经算好的树。不裁权时用同步的 `resolve_public`。

裁决入口是 `NavigationAccess`，`navigation_access(闭包)` 是适配器，`AllowAllNavigation` 全放行。它与 engine 侧宿主注入的 `NavigationAuthorizer` 是两个接口：后者裁决 navigate 与 remount 的目标路径，前者裁决导航里显示哪些条目。宿主应当把两者接到同一个 authz 服务上，否则会出现「看得见但点不开」或者相反的情况。

`NavigationBadge::deferred()` 让首屏只渲染一个空壳，推送端用 `navigation_badge_target(key)` 定位、`navigation_badge_html(key, text, color)` 生成内容，经 `EventContext::morph` 送达。`Breadcrumb::from_navigation` 按激活分支生成层级，最后一段强制渲染成带 `aria-current="page"` 的纯文本而不是链接。`SubNavigation` 复用同一套激活判定，渲染在内容区顶部。

#### Fly 的 Resource 是显式契约

`ResourceContract` 声明形状与数据操作，框架不推断任何一项。形状方法是关联函数：`routes`、`label`、`plural_label`、`record_label`、`key_field`、`table(state)`、`form`、`infolist(record)`、`validator`、`dehydrator`、`record_value`、`record_id`。数据操作取 `&self` 与可信 `Viewer`：`records` 交出 `Arc<dyn RecordSource>`，`find`、`create`、`update`、`delete` 返回 `ResourceFuture`。

`access(viewer, id)` 是必须实现的异步权限入口，返回默认拒绝的 `ResourceAccess`。`ResourceOperation` 覆盖 `List`、`Create`、`View`、`Update`、`Delete`；`id == None` 检查列表与新建，`Some(id)` 检查指定记录。每次 mount、event 与列表取数重新授权，不从客户端状态恢复授权结果。列表行链接和内置动作按记录权限显示；`without_delete`、`without_row_delete` 与详情页默认关闭的删除操作也阻止直接事件调用。

`actions()` 声明 `ResourceAction`，`ActionScope` 区分 Page、Record 和 Bulk。外观、Modal、Validator 与 Dehydrator 复用 SDUI，事件目标、记录参数及 modal key 由 Fly 绑定。`authorize_action(viewer, action, id)` 默认拒绝，每次渲染前及执行前重新检查；批量动作在任何写入前逐条授权。列表只接受当前页的规范化 ID，详情和编辑只接受绑定记录；批量最多 100 条，拒绝重复、空集合和已失效的选择。`run_action` 接收类型化 `ActionTarget` 和当前 modal 的提交面，不混入其他表单、行或表格状态。失败保留弹窗与输入，成功刷新列表或记录；新建和编辑成功后重新进入当前页面，放弃未保存输入。service 负责字段白名单、事务、幂等及写入时的租户条件。具体声明和独立 consumer 见 [Fly README](../plugins/livecell/fly/README.md)。

`ListPage`、`CreatePage`、`EditPage` 与 `ViewPage` 是四个按契约组装出来的 `LiveComponent`，共用 `ResourcePage` 提供的标题、页头与动作。四个页面把这份 chrome 同时交给 `LiveComponent::title`、`heading` 与 `subheading`，因此首屏 `<title>`、页根的 `data-kxed-title` 与 `<h1>` 读同一份取值。文档标题固定在页面类型上（`Note`、`Edit Note`），页头在取回记录后换成记录名（`First note`、`Edit Second note`），两者不必相同。页面之间只用 URL 跳转：`ResourceRoutes` 给出 index、create、view、edit 四条地址与对应的 `{id}` pattern，列表整行链接指向编辑页或详情页，id 按 path 分量编码。列表页的查询状态全在 URL 里，与 3.1 节的表格规则一致。编辑页每次 mount 重新 `find` 记录，不依赖进程内存里的残留。

`RelationPages::new(ResourceRoutes::new("/projects/{project}/notes"), "project", factory).register(&runtime)` 在父记录下注册四种 CRUD 页面。factory 接收从路由解析的类型化父 ID，返回绑定该父记录的 Resource。每次 mount 与 Remount 都重建 service，页面复用现有的权限、校验、表单恢复与事件流程；factory 不执行一次性业务副作用。所有父路径参数逐段编码到生成的 URL，子记录参数与父参数不能同名。service 仍须每次检查父、子记录权限，并在查询、总数与写入中保留父归属条件，不能从表单更改绑定。四种页面也提供 `with_routes(resource, routes)` 构造函数，接收宿主已绑定的地址。

kxed 的组件树不执行 SQL，表单与表格不从模型元数据推断。写操作经 handler 调用 service，关联操作、软删除与租户 SQL 条件由 service 实现。

Fly 的可选 `seaorm` 模块提供 `SeaOrmStore<Entity>`。调用方传入已建立的连接、列权限、异步 scope resolver 与显示投影；它实现 `records`、`list`、`find`、`create`、`update`、`delete`。`DataScope` 把可信归属条件应用于查询、总数与写入，并固定新建的归属列；`ColumnRule` 限定可写入、搜索、筛选、排序与分组的列。`RecordKey<T>` 支持 tuple 复合主键。adapter 使用 Entity 查询 API，业务校验与副作用仍在 Resource service 中执行。

`SeaOrmStore::has_many` 用完整父主键与外键的显式映射构造 `HasMany`。它在同一数据库事务中提供关联记录的列表、CRUD、`associate` 与 `dissociate`；每次检查父、子 scope，查询和写入保留归属条件，客户端不能修改外键。关联到其他父记录前必须先解除原关联；解除时保留 scope 固定列，只清空可空外键。关联动作的业务权限由 service 在执行处检查。

中间表的 `HasMany` 经 `many_to_many` 接入目标实体，构造 `ManyToMany`。父、目标和中间表分别声明 scope，外键显式映射完整主键。它提供列表、CRUD、`attach`、`detach` 与 `update_pivot`；目标和 pivot 的组合写入在同一事务中完成。列表使用 SQL join，投影的 `pivot` 对象与 `pivot.<column>` 查询前缀受中间表列权限限制。同一父与目标的关联由完整外键唯一约束保护。`detach` 保留目标，`delete` 删除目标；删除共享目标必须由 service 授予对应权限。

独立 crate 选择 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`；facade 选择 `livecell-fly-seaorm` 加对应 `seaorm-*` 驱动 feature。数据源由使用者决定，与进程数量无关。完整接口合同见 [`Fly README`](../plugins/livecell/fly/README.md)，仓库外消费者见 [`fly-seaorm-consumer`](../tests/repo/fixtures/fly-seaorm-consumer)。

`Dashboard` 是 header、body、footer 三段 widget 栅格，可配基础与三档断点的列数以及 widget 排序，复用 3.2 节的 widget 与响应式栅格，不新造断点体系。

#### 用 `MountContext::reason()` 抑制重挂副作用

`MountReason` 有 `Initial`、`Navigate` 与 `Remount` 三个取值。只有 `Initial` 是业务意义上的首次进入；`Navigate` 是站内跳转，`Remount` 是 owner 进程消失后在新节点上重建同一个页面。占号、写草稿行、发通知、写审计这类一次性副作用必须只在 `Initial` 下发生，否则一次节点置换就会把它们再做一遍。

`ResourceContract::mount_form(viewer, reason, form)` 在 create 与 edit 页授权成功后调用，`viewer` 与 `reason` 原样传进来。取数与回填不受限制，三种取值下都应该照常执行。

#### 租户权限与数据条件

路径级授权中，casbin 的 domain 来自 `Identity::tenant()`，`RouteAuthorizer` 将 `Viewer` 的 tenant 交给同一个 enforcer。Fly 的 `access` 进一步判断资源和记录权限。`ViewerProfile.roles` 只用于展示，不能替代当前权限查询。

数据条件由 service 表达。`records(viewer)` 的查询和总数必须使用可信 viewer 的租户条件，不能从 `TableQuery`、表单或 action metadata 推断身份。`find`、`update`、`delete` 需要同时约束主键和租户；`create` 从可信上下文写入租户列。权限检查完成后，写入语句仍须保留这些条件，防止记录归属发生并发变化。

租户路由使用路径段，例如 `.page("/t/{tenant}/orders", ..)` 加 `MountContext::param("tenant")`。路径里的租户标识与 viewer 的租户必须比对后才能使用。`TenantSwitcher` 只提供切换界面，不建立数据权限。

### 3.7 认证页面

认证是用户名加密码，加可选 TOTP。`LoginForm` 给出 username、password 与 remember 三个字段，autocomplete 分别是 `username` 与 `current-password`。密码走 `TextInput::password()`，因此默认敏感：值不进 `data-livecell-store` 快照，重挂后为空。

TOTP 分三个表单。

`TotpChallenge` 是六位数字验证。控件带 `inputmode="numeric"` 与 `autocomplete="one-time-code"`，`Rule::regex("[0-9]{6}")` 同时产出 `pattern` 属性与服务端判定。

`TotpSetup` 展示密钥与 otpauth URI，两者只读可复制并排除在提交面之外。二维码是 `qr(Html)` 插槽，不引入二维码库。恢复码列表配一个 `Rule::accepted()` 的确认框。

`TotpDisable` 要求当前密码或验证码二选一。判定挂在密码字段上，错误因此只出现一次。

四个表单各自给出 `schema()`、`validator()` 与可选的 `submit(Action)`。`SimplePage` 是配套的窄页面壳，用于登录这类不在面板骨架里的页面。

RFC 6238 的计算不属于 schema 层。密钥生成、时间窗口与漂移容忍是 auth plugin 的服务端职责，放进组件树会让渲染层持有密钥。

密码重置、邮箱验证、更换邮箱与邮件 MFA 四项不实现。理由是 kxed 不做邮件。这四项都以「向用户拥有的邮箱投递一次性凭据」为前提，没有邮件通道时它们没有可实现的形态。做成半截接口只会让使用者以为存在一条可用的找回路径。账号找回由产品自己在 auth plugin 之上实现，走什么通道由产品决定。

## 4. Transport 合同

统一入口是 `/_livecell`（可通过 `LivecellPlugin::endpoint` 改为其他绝对路径）：

| 请求 | 用途 |
|---|---|
| `GET /_livecell` | 返回 `protocol` version 和 `transport` 数组 `get/query/post/websocket`；不执行 component handler |
| `QUERY /_livecell` | 带 request content 的只读 component query，不允许 update、action、副作用或 revision 增长 |
| `POST /_livecell` | HTTP event、update、navigation、drop 和 render response |
| `POST /_livecell/upload` | 原始文件字节上传；成功后的 descriptor 通过普通 update 进入组件状态 |
| `GET /_livecell` with WebSocket Upgrade | 默认双向 event、patch、notify、navigation 和 realtime transport |

页面首屏使用业务 URL 的 GET route，不把所有页面伪装成 `/_livecell`。WebSocket 是默认 mutation transport，未连接时同一个 logical message 可以走 POST fallback。GET 不执行 component handler。QUERY 使用独立 `QueryContext` 和不可变 component receiver，协议拒绝 `updates`，响应不自动 morph，也不增加 revision。

首屏挂载复用发起该 GET 请求的业务 URL，因此天然经过 HTTP router 上 `AuthorizationPlugin` 对该 path 的裁决。`navigate` 与站内 `remount` 由客户端在 `/_livecell` 或 WebSocket 帧内自行指定目标路径，不再经过 HTTP router，engine 在解析出目标路径、查找 route 与 mount 组件之前，把路径连同 `Viewer` 交回宿主经 `NavigationAuthorizer` 重新裁决，语义与 `AuthorizationPlugin` 的 path rule 对齐：public path 放行，无 subject 拒绝，策略拒绝也拒绝，均返回 `MountError::Forbidden`（HTTP 403 / WS 拒绝挂载）。未编译 `authz` feature 或未装载 `AuthorizationPlugin` 的进程没有可用的裁决入口，这两条路径保持放行，与首屏在同等情况下的行为一致，不构成额外收紧或放松。

业务页面 GET 通过 `HttpOnly`、`SameSite=Lax` 的 Livecell session cookie 复用同一 browser session，cookie token 仍与 request identity 绑定。多个 tab 因此能拥有不同 page id 和 connection，同时共享 session notification mailbox；DOM 不暴露该 session token。

QUERY、POST 和 WebSocket 共享同一个 versioned message、response decoder 和 effect pipeline，但各 adapter 保留自己的 method、连接和副作用约束，不形成第二套 DOM 模型。browser API 中，`$kxed.request.get()` 发现 capability，`query(...)` 强制只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation，连接未 ready 时该命令立即以 `Livecell WebSocket is unavailable` 拒绝；`call/update/batch` 的默认 `auto` 策略优先使用 WebSocket，连接不可用时以同一个 event id 和同一份 wire message 走 POST。

文件字节不编码进 JSON 或 WebSocket frame。`FileUpload` 输出 `data-livecell-upload`，官方 `kxed:upload` extension 通过 `$kxed.request.upload` 上传原始 bytes 并提供 `upload.started/progress/completed/failed` hook；上传成功得到 `UploadedFile { token, name, content_type, size }` 后，通过现有 `$kxed.request.update` 写入字段并触发正常 validation、revision 和 morph。`UploadHandler` 是应用注入的异步存储边界，底座不读取任意磁盘路径，也不决定本地磁盘、对象存储或临时文件策略。上传前后都重新校验 page、connection、CSRF、revision 和 viewer，页面已关闭或 revision 已变化时 fail closed。

## 5. Wire protocol

每个 client request 至少包含：

```json
{
  "version": 1,
  "connection": "opaque",
  "page": "opaque",
  "csrf": "opaque",
  "revision": 7,
  "event_id": "opaque",
  "kind": "event",
  "target": "component-root",
  "payload": {},
  "updates": [
    {"path": "field:query", "value": "rust"}
  ],
  "calls": [
    {"method": "loadUserView", "params": [142], "metadata": {}}
  ]
}
```

server response 必须包含 `version/page/revision/assets/effects`；`connection/csrf/event_id/returns/dispatches/error` 按 response 类型和内容出现。例如：

```json
{
  "version": 1,
  "page": "opaque",
  "revision": 8,
  "assets": [],
  "returns": [null],
  "dispatches": [
    {"name": "advanced-search-reset", "params": [], "self": false}
  ],
  "effects": [
    {
      "kind": "morph",
      "target": "counter",
      "html": "<div data-livecell-id=\"counter\">...</div>"
    }
  ]
}
```

`error` 是可选 terminal command outcome。batch 前序操作已经改变状态而后续操作失败时，服务端不会伪造事务回滚，而是消费一次 revision、morph 当前真实状态、缓存该 event id 的失败结果，并返回 `error.code/message/operation_index/target`。相同请求重放得到相同 outcome，不重复前序副作用。

`updates` 表达字段状态同步，`calls` 表达显式方法调用，`returns` 与 `calls` 按顺序对应。handler 使用 `EventContext::return_value` 返回值，使用 `dispatch` 或 `dispatch_self` 产生浏览器事件。一批操作在同一 page revision 内顺序执行，共用一个 `EventContext`，最后只做一次整批 render decision。Event 和 Query 必须携带至少一个结构化 operation，服务端不会回退到 `target/payload` 调用 component；connect、navigate 和 drop 不携带 operation。Button 的 `arguments/metadata` 和 `$kxed.request.call/batch` 都进入同一 `calls` 结构，不存在另一套 action payload。

服务端持有 Rust component，因此不把完整组件状态序列化到浏览器，也不复制 PHP Livewire 的客户端 snapshot。`page`、`connection` 和 `revision` 共同定位并校验服务端状态。

核心 effect 集合是 `morph`、`redirect`、`navigate`、`validation` 和 `event`。其他 `kind` 在服务端表示为 `Effect::Custom`，浏览器先交给 `$kxed.effect(kind, handler)`；没有 handler 时派发 `kxed:effect`，核心不猜测第三方 UI。未知 version、request kind、target 或超限 payload 必须 fail closed。

响应中的 `assets` 是结构化 Style/Script descriptor。浏览器必须在任何 morph 前按 Style、BeforeAlpine、Alpine、Application 顺序安装并按稳定 key 去重；动态页面不能补装错过启动时机的 Alpine 前置脚本。单个 WebSocket 文本帧仍受 kxed 的 64 KiB 上限，大响应由 Livecell transport 使用 24 KiB 原始数据的有界 hex chunk frame 重组为同一个 `ServerMessage`，不改变 effect 或 DOM 模型。

默认 server 限额和 browser 硬上限是协议合同的一部分：

| 资源 | server 默认 | browser 硬上限 |
|---|---:|---:|
| request JSON | 64 KiB | 由 HTTP/WebSocket request transport 限制 |
| 单文件上传 | 32 MiB | server hard cap 64 MiB |
| 单批 `updates + calls` | 128 | 不适用 |
| 完整 response JSON | 12 MiB | 16 MiB |
| 单段 morph HTML | 8 MiB | 8 MiB |
| `returns` / `assets` | 各 128 | 各 128 |
| `effects` / `dispatches` | 各 256 | 各 256 |
| WebSocket chunks | 512 | 512 |

browser decoder 还限制 JSON depth 32、总 node 65,536、单 object 256 properties、单 array 4,096 items、通用 string 1 MiB、单 dispatch 128 params、wire field 256 UTF-8 bytes、effect kind 64 bytes、URL 16 KiB 和 asset key 1 KiB。server `LivecellLimits` 暴露对应的 request、response、HTML、数量和 chunk 限额；custom config 不能超过 64 KiB request、128 operations、browser 的 16 MiB response、8 MiB HTML、128 returns、128 assets、256 effects、256 dispatches 和 512 chunks 硬上限，response limit 不能低于 8 KiB，HTML 同时不能超过 server response limit。kxed adapter 还要求 response limit 不超过 `max_websocket_chunks × 24 KiB`，所以默认 512 chunks 对应 12 MiB WebSocket response capacity。超限 command 返回可发送的 terminal `resource_limit` outcome；navigation 额外预留 4 KiB 给失败结果，不能生成一个客户端无法接收的错误响应。

`connection` 和 CSRF 是 opaque、不可预测并与 session/identity 绑定的值：两者各由 16 字节 `getrandom` 随机数编码为 32 个 hex 字符。`page` 在 `N=1` 且未开启 `livecell.forward.enabled` 时同样是 32 hex 的纯随机值；开启转发后前置 16 hex 的 pinned tag，见 8.1 节。`revision` 只在同一个 page 内单调递增；navigate 挂载新 page 后可以从 0 重新开始，浏览器不得跨 page 比较 revision。过期 request 返回 conflict。`event_id` 在有界窗口内去重，重复提交不能重复执行业务 action。page 级 revision 要求客户端同一时间只发送一个命令；尚未发送的同 target `live` event 可以替换，已经发送的 event 不能假装被浏览器取消。

## 6. Render 和 morph

公开 component API 以普通 Rust builder 和 trait 表达，不创建编程语言级 DSL。初始能力包括：

```rust,ignore
TextInput::make("name").required().live()
TextInput::make("query").live_with(LiveBinding::new().on_change().on_blur().on_focus().debounce(200))
TextInput::make("search").live_with(LiveBinding::input().throttle(300))
TextInput::make("title").live_with(LiveBinding::new().on_blur())
TextInput::make("code").live_with(LiveBinding::new().on_enter())
TextInput::make("lookup")
    .on(DomEvent::Focus, EventAction::new("opened"))
    .on(DomEvent::Blur, EventAction::new("validate").value())
    .on(DomEvent::KeyDown, EventAction::new("search").key("Enter").value().prevent_default())
TextInput::make("email")
    .label(|ctx| format!("Email ({})", ctx.name()))
    .placeholder(|ctx| format!("Enter {}", ctx.name()))
    .value(|ctx| default_for(ctx.name()))
    .required_if(|ctx| ctx.state().unwrap_or_default().is_empty())
```

`live()` 是 input 触发的服务端字段更新，默认 debounce 为 150 ms。`live_with` 可组合 input、change、focus、blur 与 Enter；没有 input 时默认立即更新，也可显式设置 debounce。`throttle(ms)` 首次立即发送，在间隔内保留最后一次值，到期发送；持续输入不会无限延后。debounce 与 throttle 互斥，最后设置的策略生效。中文输入法组合期间不发送中间 input，也不响应确认候选词的 Enter；组合结束后发送最终输入。事件只读取绑定控件自身，不把子控件的冒泡输入解释为父模型值。

`on(DomEvent, EventAction)` 独立绑定原生事件动作，适用于 HTML 元素、`HtmlAttributes` 和 SDUI 字段。支持 click、dblclick、submit、input、change、focus、blur、keydown 与 keyup。`arguments`、`metadata` 保留结构化数据，`value()` 把触发控件当前值追加到参数尾部，checkbox 与多选保留 bool 或数组。`key("Enter")` 按 `KeyboardEvent.key` 精确匹配，`self_only()` 排除子元素事件，`prevent_default()` 阻止浏览器默认行为；click 与 submit 动作自动阻止默认跳转或提交。参数按 JSON 解析，不执行表达式。

同一次事件同时命中字段绑定和动作时，字段更新与动作在一个请求中发送，使用动作的 debounce/throttle。其他待发送字段值在动作调用前一起取当前 DOM 值；显式 `$set` 暂存按既有规则合入。离开页面、runtime 清理或元素脱离 DOM 后，待发送计时器不能把旧值带到新页面。业务 handler 仍必须验证参数和权限。

此 API 对齐 Livewire 的常见交互语义，不解析 `wire:*` 属性或 PHP 表达式。Livewire 4.x 的普通 `wire:model` 默认延迟到动作提交，`.blur`、`.change`、`.enter` 与 `.live` 可组合；这里的 `LiveBinding` 专门声明服务端更新，本地联动使用 `$get`/`$set`。官方对照由 Context7 与 web 核对：[wire:model](https://livewire.laravel.com/docs/4.x/wire-model)、[actions](https://livewire.laravel.com/docs/4.x/actions)。

底座同时支持：

1. 配置链；
2. 全部取值方法上的 `Closure<T>`（静态量或 `Fn(&ClosureCtx<'_>) -> T`）；
3. 自定义 component 或整页 component。

HTML text、attribute、URL 和 JSON script context 分别 escape，不能共用一个不区分上下文的 escape 函数。当前 `LiveComponent::event` 和 `query` 显式匹配 `ComponentEvent.target`；target、params 和 metadata 都来自不可信 request，未识别的 operation 必须由 component handler 明确拒绝。声明式 action registry 不属于当前底座公开 API，底座也不把任意字符串反射成 Rust 方法。

每个可 morph 的 region 使用稳定、安全的 token，同时输出 `id="lc-{token}"` 和 `data-livecell-id="{token}"`。browser runtime 使用 `getElementById` 定位，并在同一 animation frame 内按 target 合并 morph。Alpine Morph 的 key 优先级是 `data-livecell-key`、`data-livecell-id`、`id`：同一 page 和同一 region 的稳定 key 保留未被替换的 Alpine state、焦点、selection 和 dirty input；站内导航产生新的 page id，page root key 改变并替换旧 subtree，因此旧页面的 Alpine local state 不会留到新页面。

`EventContext` 默认启用 page render，并公开四个明确的 render control：

- `morph(target, html)` 登记指定 region 的 `morph`，但不关闭默认 page render；响应先应用 page root，再应用显式 region。
- `patch(target, html)` 等价于登记该 region morph 并关闭默认 page render，适合 handler 已经能够权威 render 该 region 的场景。
- `skip_render()` 只关闭自动 page root render，已经登记的 effect、dispatch 和 notification 仍会交付。
- `render_page()` 重新启用自动 page root render，可在同一批操作中覆盖更早的 `patch` 或 `skip_render` 选择。

底座不扫描字段依赖，也不猜测 event target 对应哪个 DOM region。没有显式 render control 时，event 产生完整 page root morph；选择 `patch` 时，region HTML 必须由 handler 明确提供。command handler 返回 error、`invalidate(...)` 产生 validation error，或 handler 显式登记 `Effect::Validation` 时，server 无条件 render 当前真实 page state 和 validation state，即使此前调用过 `patch` 或 `skip_render`。该权威响应移除同一 command 中非 notification 的显式 region morph，以 page root 为准，避免部分成功状态或过期局部 HTML 覆盖错误页面。

`Html` 同时携带 markup 和去重后的 `Assets`。完整 component render、`EventContext::morph/patch`、`NotificationRenderer` 返回值和 `LivecellRuntime::realtime(topic, target, html)` 都把动态 Style/Script descriptor 放入同一响应或 push，server 先校验并登记资产，browser 再在 morph 前安装。validation 或 command error 丢弃被撤销的 partial morph 及其专属 assets，改用权威 page render 的 assets。直接构造 `Effect::Morph`、`push(topic, effect)` 或 `broadcast(effect)` 不携带 `Html` 的 asset metadata；需要动态 HTML 资产时必须使用接收 `Html` 的 API。

Alpine 未 ready 时 morph effect 排队。目标缺失或普通 command morph 失败时，runtime reject command、派发 `livecell:error` 并 fail closed，不自动 `reload` 或 `assign` 当前页面；navigation response 应用失败时，只有存在经过同源和无 hash 校验的 `navigate` effect 才执行 navigation-specific 整页恢复。morph 完成后 runtime 重新取得当前 page root，再向它派发 `dispatch_self` 事件，避免把事件交给已被替换的旧 DOM。

## 7. 页面和状态生命周期

```text
initial GET -> mount -> render -> connect
event -> validate -> handle -> render decision -> effects
navigate -> mount new -> finalize session state -> drop old -> morph -> update URL/history
disconnect -> retain within bounded resume window or drop
resume -> authenticate -> restore subscriptions -> continue
expiry/shutdown -> drop -> leave all topics -> release state
```

站内导航必须更新 path/query 和 History API。`popstate` 重新请求目标 page。redirect 与 navigate 分开：redirect 执行浏览器级跳转，navigate 挂载新 server page 并返回新 connection、CSRF、assets 和 HTML，再由浏览器更新 History。`EventContext::navigate` 是 deferred lifecycle outcome，只有整批 operation 无 command error 和 validation error 时才执行；失败响应保留旧 page，不能只改变 URL。导航 morph 的新 page root 使用新 page id，确保旧页面的 Alpine local state 和 pending live timer 一起退出。404 与 403 是 page outcome，不伪装为成功空页面。

`LivecellLimits` 对全局 page、每 session page、每 page topic、request/response/HTML、每批 operation、dedup/retired event、session notification、notification channel、resume TTL 和 sweep 周期设置显式上限。默认值：

| 字段 | 默认 |
|---|---:|
| `max_pages` | 4096 |
| `max_pages_per_session` | 32 |
| `max_topics_per_page` | 64 |
| `max_dedup_events` | 128 |
| `max_retired_events` | 4096 |
| `max_notifications_per_session` | 128 |
| `notification_channel_capacity` | 128 |
| `resume_ttl` | 300 s |
| `sweep_interval` | 30 s |

自定义配置只能通过 `LivecellRuntime::try_new` 或 `LivecellPlugin::with_config` 进入运行时，零容量、零时长和超出 browser protocol 硬上限的组合会在启动前返回错误；`LivecellPlugin::build` 再次执行同一校验并追加 WebSocket chunk capacity 检查。任意业务 component 内部 Rust state 的内存大小不由 Livecell 自动计量，component 自身仍必须采用有界集合。resume lease 按 page 记录最近有效请求时间和活动连接数，page 在仍有连接或距最近活动不足 `resume_ttl` 时视为存活；同一 session 的在线 page 不能延长其他 page 的生命周期。adapter 以 `livecell-page-sweep` managed task 按 `sweep_interval` 周期调用 `sweep_expired`，runtime 自身也在 mount、connect、command handle 和 topic push 前先清理过期 page；断线不能永久保留 component 或 topic membership。

## 8. 多进程与部署

### 8.1 状态位置与 Pinned 归址

`LivecellRuntime` 把组件运行状态保存在持有该 page 的进程内存中：

- page 表：每个 page 的 `connection`、`csrf`、`revision`、viewer、所属 session、topic 列表、Rust component 实例、field store 和有界的已处理 outcome 队列；
- session 表：每个 browser session 的 viewer、page lease（最近活动时间与活动连接数）、notification mailbox 和 push channel；
- retired event 队列、动态 asset registry 与 route registry。

在 `N=1` 单进程模式下，page token 是 32 hex 的随机值，engine 用默认的 `LocalAddressing`；在 `N>1`（配置 `fabric.seeds`）或显式开启 `livecell.forward.enabled` 时，adapter 把自己的 Pinned `PageAddressing` 实现装进 runtime，mint 出 48 hex 的 token：前 16 hex 是 `pinned_tag(NodeId, generation)`，后 32 hex 保持随机熵。

pinned tag 是固定 context 的 blake3 派生值，没有完整性绑定：任何持有本节点合法 token 的用户都能读出该节点的 tag，并构造带同一 tag、随机后缀的伪造 token。伪造的后果被限制在两处：owner 节点查不到该 page，返回 `PageNotFound`；接入节点最多在本地新建一个 page，并受 `livecell.forward` 的准入闸与 `max_pages` 约束。owner 侧的 `mount_in_session` 在 session 失效时返回 `Missing`，因此伪造的 session cookie 不能指定由哪个节点承担渲染与 page 配额。残余风险是每个请求可以定向到某一个节点发起一次跨节点 Render ask，该面已经落在准入闸的限流范围内。要消除它需要一个全集群一致、外部 HTTP 客户端拿不到的密钥来给 tag 加 MAC；`FabricHandle` 当前不暴露这样的 secret，因此该加固状态是 `UNKNOWN`，解除条件是 Fabric 提供由 `fabric.psk` 派生的只读 cluster secret，并同步调整本节的 token 长度合同。

`Locality::Gone` 判定（`gone_grace`，默认 3s：接入节点在成员表里连续观察不到 owner 超过该时长才判 Gone）不是「对端已死」的证明，只是一个活性超时；成员误判、GC 停顿或短暂网络抖动都能触发它，而重挂路径不会向原 owner 发送任何 fence、作废或广播消息，原 page 只由 `resume_ttl`（默认 300s）到期后的 sweep 兜底回收。因此重挂窗口内，原节点上的旧 page 与新节点上重挂出的新 page 可以同时存活，最长持续到 `resume_ttl`。`Resident::activate` 不受此影响：`Resident::activate` 的归属唯一性由第 5 节的 HRW/quorum/接管门控保证，与这里的 page 重挂是两套独立机制。`mount()` / `activate()` 因此不得承载「在线设备登记」「入座」「唯一持有某资源」这类要求全局唯一性的副作用；这类语义必须落在 Resident 而不是 Livecell page 上。

### 8.2 跨节点透明代理与集群扇出

当网关或轮询负载均衡把后续请求打到非 owner 节点时，adapter 自动进行 Locality 判定并透明代理：

1. **HTTP 消息转发**：外来节点通过 Fabric `KIND_PLUGIN_SESSION`（kind 29）segmented 帧向 owner 节点发起 `ask_owner(Message)`；大报文通过两阶段分段流式传输（stream stage）；owner 执行 handler 并将 morph 结果返回给代理节点输出给浏览器。
2. **WebSocket 跨节点代理**：非 owner 节点接收到客户端 WebSocket 连接时，通过 `KIND_PLUGIN_SESSION` 的 `Connect`/`Message` ask 与回推 tell 在 mesh 上双向代理客户端帧与服务端 response/push 流。
3. **上传三段式**：外来节点收到 `POST /_livecell/upload` 时，首先向 owner 节点申请票据（`UploadAuth` 校验 page/CSRF/revision 凭据）；凭据合法后在本机调用 `UploadHandler` 将文件字节写入全集群共享存储；最后向 owner 发起 `UploadCommit` 挂载已上传文件。原始文件字节永不过 mesh，mesh 只传输凭据、票据和摘要。
4. **集群扇出**：`push` 与 `broadcast` 经 Fabric relay tell 扇出到全部存活节点，各节点在本地内存遍历匹配的 page/session 完成渲染投递。跨节点 relay 是尽力而为的 tell，不 ack、不重传：发送侧对端 peer credit 耗尽时整帧丢弃，`LcRelay` 携带按 `(NodeId, Topic)` 递增的 `seq`，接收侧发现 `seq` 不连续即判定发生过丢帧，在本地投递前先补一条 `livecell:realtime-lagged` effect 帧，语义与本机 broadcast lagging 一致。分块帧在接入节点重组成整条消息后才投递给浏览器；通道满或组装冲突同样整条丢弃并补 `livecell:realtime-lagged`，不会出现半份组装。owner 回推的帧携带接入节点 epoch，接入节点校验后才投递。`notify` 与 `notification_action` 不广播：按 session token 的 pinned tag 单跳 `ask` 归属节点，session 判 Gone/Unsettled 时直接返回 `SessionNotFound`、不重试、不广播。

Pinned 放置按精确 `(NodeId, generation)` 查找，不受 `fabric.placement.quorum` 约束（见 [`RESIDENT.md`](RESIDENT.md) 第 5 节）。因此放置面 degraded 期间 page 继续可用，而同一页面内发起的 Resident 调用返回 `Unavailable`。

接入节点的转发准入闸对 HTTP 转发、WebSocket 中继和 `POST /_livecell/upload` 统一生效：并发闸 `try_acquire` 失败直接 503 不排队，按来源限流使用定长 4096 桶的令牌桶。限流 key 默认不采信 `X-Forwarded-For`，改为请求自带的 page 或 session token；只有把 `livecell.forward.trusted_proxy` 设为 `forwarded_headers` 才取该 header 的首段，语义与 `security.trusted_proxy.policy` 一致。

### 8.3 状态恢复合同与「能保/不能保表」

`livecell.recovery.max_store_bytes` 与 `livecell.forward.max_pending_uploads` 在 plugin start 期经 `LivecellRuntime::host_limits` 注入 engine，分别约束 store 快照体积与待提交上传票据数。这一层只约束序列化后的快照大小，客户端经 Event 或 Remount 提交的字段路径（如 `a.100000000.b`）在写入 store 之前另受路径级上限约束：路径段数 `<= 32`、单个数组下标 `<= 4095`、按下标估算的全路径可新建元素总量 `<= 4096`；判定只看路径本身、不查现有长度、不分配任何内存，三项同时成立才允许写入，否则整条操作拒绝。这道检查排在实际 `Vec`/`Map` 扩容之前，防止一个深下标路径在检查体积上限前就把单条 store 撑到数 GB。

当 owner 节点崩溃、优雅下线（drain）或实例被置换时，旧 page 状态随之消失。开启 `livecell.recovery`（默认 `auto`）后，系统由 `Effect::Remount` 驱动 store 快照重挂：

- 当代理节点确认 owner 节点已离线并走完 `gone_grace` 时，返回 `StatusCode::OK` 且携带 `{"kind":"remount","reason":"gone"}` 的 remount 信号；owner 可达但拒绝服务时 `reason` 为 `unavailable`；
- 信号体回显触发命令的 `event_id`。HTTP 转发、WebSocket 代理与本机死 page 三条合成路径都回显，没有触发命令的推送帧不带该字段。浏览器靠它让在途命令失败并复位命令队列；缺了它 remount 命令发不出去；
- 浏览器 runtime 拦截 remount 信号后，抓取当前 DOM 表单脏值并与服务端此前同步的 `data-livecell-store` 快照合并，发起全新的 `remount` 请求；
- 新节点重新 `mount` 组件，重挂后恢复表单输入值与页面布局。重挂在 `resume_ttl` 内按 `(旧 page token, event_id)` 幂等回放，重复提交返回同一结果而不新建 page；
- `livecell.forward` 关闭而 `livecell.recovery` 开启时，`ClientKind::Remount` 的 POST 直接走本地重挂并返回 morph，不会再回一条 remount 信号。

服务端 store 快照超过 `livecell.recovery.max_store_bytes` 时页面根节点带 `data-livecell-store-truncated`。浏览器消费该标记：超预算时派发 `livecell:restore-truncated`，detail 为 `{paths, store}`；`livecell:remounted` 的 detail 为 `{restored, truncated, store}`。

字段可以用 `.sensitive()` 标记为敏感、用 `.restorable()` 撤销该标记。`TextInput::password()` 默认敏感：值不进 `data-livecell-store` 快照，控件也不带 `data-livecell-restore`，因此重挂后该字段为空。需要旧行为的调用方在 `.password()` 之后显式接 `.restorable()`。

#### 能保/不能保表

| 类别 | 项目 | 行为与原因 |
| :--- | :--- | :--- |
| **能保** | 表单已输入字段（field_store） | 服务端实时回显 store 快照，重挂时合并回组件 schema 字段；标记 `.sensitive()` 的字段除外 |
| **能保** | 客户端 DOM 脏值与未防抖输入 | 浏览器 `captureFormState` 在重挂前抓取 pending 键入优先覆盖 |
| **能保** | 页面 URL、路由与 Query | 浏览器携带当前页面真实 path 发起 remount 请求 |
| **不能保** | Rust 组件 struct 私有内存字段 | 纯内存字段未持久化，重挂时执行全新 `mount` 重新初始化 |
| **不能保** | Alpine 局部前端态 | 纯前端 UI 状态（如 `x-data="{open:true}"` 模态框展开状态）重置为初始 DOM 默认值 |
| **不能保** | 进行中的大文件上传流进度 | 上传网络连接中断，需客户端重新发起文件上传 |
| **不能保** | `.sensitive()` 字段与 `password()` 输入 | 值不进 store 快照，重挂后为空；显式 `.restorable()` 可换回可恢复行为 |
| **不能保** | 已退役的 event id 去重环 | 实例重建后拥有全新的去重 ring，不追溯历史 event id |
| **不能保** | 节点崩溃瞬间网络中断的未送达通知 | 随旧进程 session mailbox 丢失 |

唯一 `N=1` 可观察行为变化：上传竞态返回 HTTP 409 `UploadRaced` 代替原 404（因为凭据已签发但 commit 时目标 page 已消失）。

page 与 Resident 实体是两套独立归属：page 归属由铸造进程的 pinned tag 决定，与 Resident 的 HRW 归属互不相关，两者之间没有任何集成信号。Resident 实体迁移不会向持有相关 page 的进程发出任何通知，页面感知实体不可用的唯一途径是调用 `ResidentRef` 返回的 `ResidentCallError::Unavailable`；业务应把这个错误翻译成一次显式的 UI 重试或重挂提示，不能假定 page 会自动跟随实体迁移刷新。

### 8.4 部署硬约束

1. **共享存储**：`UploadHandler` 必须写入全集群可读位置（如 S3/OSS 对象存储、NFS/EFS 共享卷或集中数据库），禁止写入单机临时目录。
2. **集群容量上限**：集群节点数与滚动升级 `maxSurge` 之和必须严格小于 32（Fabric `MAX_NODES = 32` 硬上限，`NodeId` 位图与投影容量约束）。
3. **能力要求**：托管 Livecell 的进程必须具有 `PUBLIC_CONNECTIONS` capability（`server.public.enabled: true`），否则启动时 fail-closed 拒绝启动。
4. **与官方 SecurityPlugin 同时装载**：CSP 必须放行 script、style 与 connect，`security.body_limit_bytes` 必须不小于 Livecell 的 `max_upload_bytes`，否则进程启动期 fail-closed。推荐策略：`default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; base-uri 'none'; frame-ancestors 'none'`。校验取 `SecurityPlugin` 发布到 `AppState` 的生效策略，运维没有显式写 `security` 段时也覆盖默认组合。
5. **共享密钥**：`fabric.psk` 只保护 mesh 端点准入，不给 page token 提供完整性；Livecell 的伪造边界见 8.1 节。

## 9. 安全合同

- WebSocket upgrade 和每个 HTTP request 都经过 kxed Security、Session、Authentication 和 Authorization pipeline。
- WebSocket identity 在 upgrade 时固定并存入 connection context，不能从 client frame 声明或替换。
- private topic subscription 由 server policy 使用 connection identity 判定；topic 字符串本身不是授权证明。
- POST event 验证 CSRF；WebSocket handshake 绑定同一 session 和 CSRF proof，重连重新验证。
- event payload、component id、page id、revision、URL、redirect 和 notification action 全部不可信。
- upload field、文件名、content type、字节长度和存储 handler 返回值全部不可信；`accept` 只是浏览器提示，业务允许类型必须由 `UploadHandler` 重新校验。
- client 不能用新 `event_id` 猜测性重试 action；POST response-loss recovery 只能重放相同 `event_id` 和原始 message，browser runtime 在 8 s command timeout 后最多重放一次，server deduplication 返回原 outcome 而不重复执行业务副作用。
- error response 不泄露 snapshot secret、CSRF、session id、Identity metadata 或业务 payload。
- 多租户部署下，框架只在路径授权这一层做租户隔离，数据隔离由使用者在每条查询与每次写入里自己表达，见 3.6 节。
- `Link` 组件的 href 只接受相对路径与 `http`/`https` scheme（与 `Effect::Redirect`/`Effect::Navigate` 复用同一校验）；`javascript:`、`data:`、`vbscript:` 等其他 scheme 被拒绝，渲染为 `href="#"` 并带 `aria-disabled="true"`，不再输出 `data-livecell-navigate`。属性转义单独防 breakout，不防已转义字符串本身是可执行 scheme，两者是互补的两道闸。

## 10. 通知和 realtime

`notify` 的记录和分发属于 session，但可见性绑定通知产生时已经打开的 page。新开的并行 page 不追溯继承旧通知；站内导航也不会把旧 page 已显示的 toast 迁移到 new page，old page 从可见集合移除后，无其他可见 page 的旧通知会被清理。handler 在同一个成功 navigation event 中产生的新通知由 server 挂到 new page，并随导航响应显示；其他当时已经打开的 page 同时收到各自的通知 morph。导航后的 new page 继续属于同一 session，仍会收到之后产生的通知。关闭和已读是结构化、经过验证的 call。

page 在 mount 声明 topic subscription，底座在认证后授权。显式 page drop、page lease expiry 和 plugin drain 释放订阅；瞬时 WebSocket 断线只在有界 resume TTL 内保留对应 server page。reconnect 必须重新验证同一 identity、CSRF、revision 和服务端保存的 topic，不能盲信 client 提交的 topic 集合。session push channel 的容量是 `notification_channel_capacity`，消费落后时 adapter 向该连接投递 `livecell:realtime-lagged` client event 而不是静默丢弃。

topic 消息转换为核心可消费的结果：

- `morph`：`LivecellRuntime::realtime` 接收 `Html` 并更新指定 realtime region，同时交付该 HTML 登记的动态 assets；
- notification：先写入 session mailbox，由可替换的 Rust `NotificationRenderer` 生成 `Html`，再把 markup 和动态 assets 作为一次 `morph` delivery 投递；
- `event`：向 Alpine/browser 派发受限 client event。

在 N>1 集群下，`push` 与 `broadcast` 经 Fabric relay tell 扇出到全部存活节点并在各节点本地内存遍历投递；`notify` 按 session token 的 pinned tag 单跳 `ask` 归属节点，不广播，session 判 Gone/Unsettled 时直接返回 `SessionNotFound`。

## 11. kxed 通用接缝

kxed adapter 通过两个不绑定 Livecell 产品语义的通用能力接入 engine：

1. official/application plugin 能在 Transport graph seal 前注册由 kxed 管理的 typed WebSocket route（`PluginRoutes::ws_with_get`），并与 HTTP route 一起经过完整 pipeline、listener、admission、budget 和 shutdown；
2. `ConnCtx` 暴露 upgrade 时捕获的 `request_context()`、`identity()` 和 typed `state::<T>()` lookup。

这些能力属于通用 protocol plugin SPI。当前边界：Pinned 归址、HTTP/WebSocket 跨节点转发与 remount 决策全部在 adapter（`plugins/livecell/plugin`）内部完成，但 adapter 不直接访问 Fabric，它只认识自己声明的 `LivecellMesh` SPI（`OwnerId`、`PinnedTag`、ask 与 tell、存活成员 watch）。facade 在 `crates/kxed/src/assembly/livecell_mesh.rs` 用 `FabricHandle` 实现这个 SPI，并在 plugin 注册前放进 framework state；读不到注入位时 adapter 回落纯本地实现，`N=1` 因此不需要 Fabric。`NodeId` 不进入 `kxed_livecell` 与 `kxed-plugin-livecell` 的公开 API；engine 不引入 Fabric 依赖；engine 的第三方依赖按成熟度和维护状态选择，不以依赖数量本身为目标。

## 12. 底座验收

1. 两页 A/B 可站内切换和后退，URL、Alpine 下拉和输入状态符合合同。
2. `live` 输入到 server，validation error 留在当前页并正确 morph。
3. 保存成功产生 redirect，重复 event id 不重复保存。
4. topic push 更新指定 region，Alpine 开合、焦点和输入不丢。
5. A 页 `notify` 出 toast，切到 B 后不保留 A 的旧 toast；B 仍能接收同一 session 后续产生的通知。
6. page close/drop 后退订，后续 push 不投递到已关闭 page。
7. WebSocket 断线重连、重新认证和订阅后能接收下一条消息。
8. anonymous connection 订阅 private topic 得到明确拒绝且没有 membership 残留。
9. 未连接的 page 在 `resume_ttl` 后被 managed sweep 丢弃，`drop_component` 被调用。
10. 第三方 crate 不改 schema 层源码就能定义字段类型与 `ElementKind` 主题槽位，并拿到框架 chrome、kxed-input 基类、全套链式 builder 与 `Schema` 组合能力。
11. 导航在 mount 里 `resolve` 出可见树，被拒条目连同子树不出现在渲染结果里，`render` 期间不发起任何裁决。
12. `MountReason::Remount` 下不重复执行 `Initial` 的一次性副作用。
13. 编辑器字段的 vendor 资产只在页面用到对应字段时出现在 `<head>`，Prism 的 core 排在 language component 之前。
14. 配置了 `livecell.assets.local_dir` 后，页面引用的 hash 按磁盘那一份内容重算，旧 URL 不再出现在新页面里。

多进程场景由 `crates/kxed/tests/livecell_forward`、`livecell_fanout` 与 `cargo xtask livecell-cluster-smoke` 证明。cluster smoke 启动两个真实 OS 进程，等 `kxed_fabric_live_nodes` 收敛后依次断言：非 owner 节点上的事件转发、三段式上传落共享目录、转发指标非零、owner 被 SIGKILL 后 gone 信号携带 `event_id`、带 store 快照与 DOM 脏值的 `ClientKind::Remount` POST 拿回真 morph 并恢复表单值、同 `event_id` 重放返回同一结果、以及新 mount 的 token 仍是 48 hex 且指向存活节点。

WebSocket 跨节点代理的真实双进程运行证据仍是 `UNKNOWN`：cluster smoke 只走 HTTP 转发路径，中继逻辑由同进程 scripted peer 测试覆盖。解除条件是在 cluster smoke 中建立一条落在非 owner 节点的 WebSocket 连接，并验证跨进程 push 与 broadcast 扇出。

Resource 的 List、Create、Edit、View 四页与仪表盘由 3.6 节的显式契约组装，不由模型元数据推断，因此它们的验收落在契约实现方而不是框架：表格与表单是使用者写出来的，框架只保证组装与 URL 跳转。
