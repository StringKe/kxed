# Fly CRUD 教程

本教程从空目录创建一个内存数据驱动的 CRUD 应用，包含列表、新建、详情、编辑和侧栏导航。它使用独立 Fly 应用层，字段与布局由 SDUI 提供。完整行为见 [Fly 合同](FLY.md)。

本节的导入路径写成 facade 形式，适用于依赖 `kxed` crate 的应用。直接依赖 Livecell 各独立 crate 时按下表替换，其余不变。

| facade 路径 | 直接依赖 crate 时的路径 | 内容 |
|---|---|---|
| `kxed::plugins::livecell::` | `kxed_livecell::` | runtime 层：`LiveComponent`、`Html`、`elements`、`style!`、`Layout` |
| `kxed::plugins::livecell::sdui::` | `kxed_livecell_sdui::` | 基础组件：`Schema`、字段、表格、`PanelLayout`、`ResourcePage` |
| `kxed::plugins::livecell::fly::` | `kxed_livecell_fly::` | 应用层：`Panel`、`ResourceContract`、CRUD 页面与路由 |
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

`Cargo.toml` 的完整内容是：

```toml
[package]
name = "newsroom"
version = "0.1.0"
edition = "2021"
rust-version = "1.98"

[dependencies]
kxed = { version = "0.1", features = ["livecell-fly"] }
```

这是发布后的 crates.io 写法。kxed 发布到 crates.io 之前，改用 [README 快速开始](../README.md#快速开始)里的 git 依赖并保留 `features`，再照抄同一节的 `[patch.crates-io]` 片段，原因见[依赖补丁](../README.md#依赖补丁)。

`livecell-fly` 隐含 `livecell-sdui` 与 `livecell`，选入应用层、基础组件与 runtime。只使用基础组件时选 `livecell-sdui`，只写自有 HTML 时选 `livecell`。`serde_json` 与 `tokio` 由 facade re-export，不必写进依赖表。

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

## 3. src/main.rs

```rust
use kxed::plugins::livecell::elements::{HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::fly::{
    Panel, PanelAccess, PanelFuture, ResourceAccess, ResourceContract, ResourceError, ResourceFuture,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, Brand, ComponentEvent, ComponentFuture, EventContext, Html,
    LiveComponent, LiveError, MemoryRecords, RecordSource, RenderContext, Rule, Schema, Select, SelectOption,
    Table, TableQuery, TableState, TextColumn, TextInput, Textarea, Viewer,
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

struct PublicDemoAccess;

impl PanelAccess for PublicDemoAccess {
    fn allows<'a>(&'a self, _panel: &'a str, _viewer: &'a Viewer, _path: &'a str) -> PanelFuture<'a, bool> {
        // 此示例只有公开的临时文章；生产应用必须查询真实权限。
        Box::pin(async { Ok(true) })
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

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let _logs = kxed::logging::init()?;
    let articles = Articles::seed();
    let plugin = LivecellPlugin::new()
        .layout(Layout::new().styles([style!(file: "assets/app.css")]));
    Panel::new("newsroom", "/", Arc::new(PublicDemoAccess))
        .brand(Brand::make("Newsroom").url("/"))
        .page("/", "Dashboard", || Home)
        .resource(move || articles.clone())
        .register(&plugin.runtime())?;
    App::new()
        .runtime_config(RuntimeConfig::ephemeral()?)
        .http_bind(HTTP_BIND.parse()?)
        .plugin(plugin)
        .run()
        .await
}
```

`Panel` 统一注册页面、生成导航、检查入口权限并转发内层组件的完整生命周期。应用不需要编写包装组件。`register` 失败必须终止启动，不能使用部分注册的路由。`PublicDemoAccess` 只适合本教程的公开临时数据；生产应用应接入实际账户与租户权限，可以直接用 `livecell-fly-seaorm` 的 `SeaOrmAccountService`，接线见 [Fly 合同](FLY.md#参考实现-seaormaccountservice) 与 [fly-tenant](../examples/fly-tenant/README.md)。

`RuntimeConfig::ephemeral()` 分配 loopback 临时端口，随后的 `http_bind` 指定固定 HTTP 地址。读取配置文件与环境变量的部署使用 `RuntimeConfig::load()`。`kxed::logging::init()` 按 `RUST_LOG`（默认 `info`）把框架日志写到 stdout，plugin 失败的细节与运行期 warn 都在这里，返回的 guard 要活到 `main` 结束，见 [上手教程第 1 节](GUIDE.md#1-起点)。

## 4. 跑起来

```bash
cargo generate-lockfile
cargo run --locked
```

打开 `http://127.0.0.1:18083/`，页面上是：

- 左侧固定侧栏：品牌名 `Newsroom`，`Dashboard` 与 `Articles` 两个入口，当前页处于激活态；
- 顶栏：侧栏折叠按钮和主题开关。存在多层导航，或进入详情、编辑与新建页时显示面包屑，桌面折叠偏好与主题选择保存在浏览器 localStorage；
- 内容区：`Newsroom` 标题与一行说明。

点侧栏的 `Articles`：地址变成 `/articles`，页面不整页刷新，只有内容区被 morph 成文章列表。列表里有 `Title`、`Status`、`Body` 三列，`Title` 与 `Status` 表头可排序，工具条上有搜索框，每行末尾一个删除按钮，页头右侧是 `New Article` 主按钮。

在搜索框里输入：搜索词写进地址栏的 query，刷新与浏览器回退都停在同一份结果上。表格状态不从进程内存恢复，换进程重挂后仍是同一页。

点某一行：进入 `/articles/{id}/edit`，顶栏面包屑是 `Articles / Edit <标题>`，点 `Articles` 回到列表。表单单列限宽，底部依次是 `Save` 主按钮与 `Cancel`。改完 `Save` 落到 `update()`，弹出通知 `Article saved`。标题清空再保存会被 `validator()` 拦下，字段下方出现错误文案，`update()` 不会被调用。详情地址 `/articles/{id}` 使用 `infolist()` 在带边框的纸面上平铺 `Title`、`Status`、`Body` 三个只读字段，页头右侧是 `Edit` 主按钮。

点 `New Article` 进 `/articles/create`，填标题后 `Create` 落到 `create()`，通知 `Article created`，随后跳回列表页。行末的删除按钮先在旁边弹出 `Delete this Article?` 确认，焦点落在 `Cancel` 上，点 `Delete` 才落到 `delete()`。

还没有文章时，列表位置显示 `No Articles yet` 空态和 `New Article` 入口；搜索没有结果时表格保留，空行提示 `No matching Articles` 并给出 `Clear filters`。打开不存在的 `/articles/999` 得到 404 结果页和 `Back to Articles`，无权访问得到 403 结果页，service 读取失败得到带 `Try again` 的错误结果页。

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

本教程的列表要排序、搜索与徽标，因此自己实现 `table`；详情页要展示表单外的字段（例如创建人）时，同时实现 `record_value` 与 `infolist`。

几个方法的调用方式与页面骨架的名字不完全对应：

- `access` 每次 mount、event 与列表取数都会重新调用。`ListPage` 先用 `None` 检查列表权限，取回当前页后再对每一行用 `Some(id)` 调一次，行链接、行内删除与行动作按这一份结果显示；`CreatePage` 用 `None` 检查新建权限；`ViewPage` 与 `EditPage` 用 `Some(id)` 分别检查查看与修改权限，页头的编辑、删除入口再读同一份结果里的 `Update`、`Delete`。默认没有权限，`access` 是必须自己写的方法。
- `actions` 声明的动作在四个页面都会被装进页头或行操作，`authorize_action` 在生成可见性和执行前各检查一次，`run_action` 执行。`actions()` 留空时这三个方法都不会被调用；声明了动作却不实现 `authorize_action`，动作会被全部隐藏。
- `delete` 同时被 `ListPage` 的行内删除、`EditPage` 的页头删除与 `ViewPage` 的页头删除（需要 `ViewPage::deletable()`）调用；`CreatePage` 不删除。
- `table_defaults` 与 `tree_parent` 只有 `ListPage` 读取：前者给初始分页、排序与筛选，后者返回父字段名时列表按 parent_id 渲染成树形表格。关联页面里的列表同样采用它们。
- `records` 不是由页面直接调用，而是经 `ListPage` 内部的数据源包装：`load`、`children` 与展开行的 `detail` 每次都用当前 viewer 重新取一次数据源。
- `record_id` 在四个页面骨架里都不被读取，创建后的跳转直接用 `create` 返回的 `Id`。教程的 `find`、`update`、`delete` 用它在集合里定位记录。

`Panel::resource` 注册全部四页。需要自定义页面组合时可以使用 `Panel::page` 与 `Panel::hidden_page` 分别注册导航入口和隐藏页面。独立使用 `ListPage` 时，`record_target` 控制整行链接：`RecordTarget::View` 去详情页，`RecordTarget::Edit`（默认值）去编辑页，`RecordTarget::None` 不添加链接。链接所指向的页面必须同时注册。

页头上的动作同样可以摘掉：`ListPage::without_row_delete()` 去掉行内删除，`ViewPage::without_edit()` 去掉详情页的编辑入口，`EditPage::without_delete()` 去掉编辑页的删除动作。`ViewPage` 默认只读，要在详情页删除得显式调用 `ViewPage::deletable()`。

`validator()` 与 `dehydrator()` 默认从 `form()` 派生。保存时服务端把表单按当前取值渲染一遍，取回其中的全部字段，非当前页签、向导非当前步、折叠面板与 Repeater 条目里的字段都在内：字段声明的 `Rule` 与 `required` 在服务端执行，不可见容器里的字段不校验；提交面从空对象开始，只写入留在提交面上的字段，disabled 字段、不可见字段与浏览器写入的表单外键（例如 `role`）都不会进 `create` 与 `update`。`.child(Html)` 里预先渲染好的字段不经过这次渲染，不在派生范围内。

要增减字段时手写这两个方法，写法是 `Validator::from_schema(Self::form()).field(&extra).without("name")`，`Dehydrator` 同理：`field` 追加字段或替换同名字段的声明，`without` 去掉一个字段及其子字段。

表单规则之外的服务端二次校验（唯一性以外的业务约束、跨字段关系）在 service 里做，失败时返回 `ResourceError::invalid(message).on_field(name)`。页面发出 warning 通知，文案同时落在该字段下方，表单与输入保留；不标字段时只发通知。唯一约束冲突仍用 `ResourceError::conflict`。

## 6. 生命周期与部署

`render` 是同步的，取数只能在 `mount`、event 与只读 `query` 中做。导航可见树、表格记录与详情数据必须提前准备好。Fly Panel 在挂载和事件处理中准备导航，并在进入内层组件前重新检查权限。直接使用 SDUI 的应用可以组合 `Navigation` 与 `PanelLayout`，自行定义页面和授权流程。

`MountReason::Initial` 表示业务首次进入。`Navigate` 是 SPA 换页，`Remount` 是换进程重建，两者都会再执行 `mount`。在 `ResourceContract::mount_form(viewer, reason, form)` 中，首次进入的副作用应只在 `reason == MountReason::Initial` 时执行。该条件不能保证业务操作全局唯一；重挂期间旧 page 与新 page 可能同时存活，service 仍需通过持久幂等键或条件写防止重复副作用。需要串行实体状态时使用 Resident，并遵守其存储 fence 合同。

N>1 部署下 `UploadHandler` 必须写全集群可读的共享存储。page 状态在持有它的进程内存里，上传票据却可能由任意接入节点发起，写进程本地目录会静默成功而另一个节点读不到。对象存储、共享卷或集中存储都可以，本地相对路径不行；`livecell.assets.local_dir` 指向的本地覆盖目录内容同样必须全集群一致，否则同一个资产 URL 会在不同进程返回不同内容。可运行样例是 [livecell-cluster](../examples/livecell-cluster/README.md)，部署时要逐项核对的清单见 [Livecell 多进程](../deploy/README.md#livecell-多进程)。

组件树不执行 SQL。`RecordSource::load(&TableQuery)` 提供表格数据；`ResourceContract` 的 `find`、`create`、`update`、`delete` 调用应用 service。框架不从模型元数据推断表单与表格。service 可以换成 SeaORM 数据服务 `SeaOrmStore`；带审计列的实体必须启用审计，删除变为软删除，见 [审计与软删除](FLY.md#审计与软删除)。

Fly 在每次页面加载、事件和列表查询时检查 `access`。`records(viewer)` 与四个数据操作接收可信 `Viewer`，service 必须在每条查询、总数统计与写入中包含租户条件。

## 7. 登录、账户与租户

本教程的 `PublicDemoAccess` 让任何人都能进 Panel。真实后台要先登录、按租户隔离数据，再按角色决定能做什么。Fly 把这件事拆给四个部件：

| 部件 | 负责 |
|---|---|
| `AccountService`（参考实现 `SeaOrmAccountService`） | 账户表、密码哈希、登录限流、TOTP、成员资格与安全戳的持久化 |
| `FlyAccounts` | 把 `AccountService` 接成 Auth 的账户 validator 与 Panel 的 `PanelAccess`，每次授权都重新读取成员角色 |
| `AuthPlugin::with_sessions()` 加 `SessionPlugin` | 可撤销的认证记录与 cookie 存储，登录后的 session 由它们保存 |
| `FlyAccountPlugin` | 注册登录、二次验证、账户与租户切换路由 |

认证只有用户名、密码与可选 TOTP，没有邮件，因此不提供密码重置、邮箱验证与邮件 MFA。

### 接线

可运行的完整接线在 [fly-tenant](../examples/fly-tenant/README.md)，由 `cargo xtask fly-cluster` 用多个真实进程覆盖。主干是下面几步，`Panel` 用 `FlyAccounts` 代替 `PublicDemoAccess`：

```rust
let service = Arc::new(SeaOrmAccountService::new(database.clone(), totp_key, "my-app")?);
let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/orders", service.clone())?);
Panel::new("admin", "/t/{tenant}", accounts.clone())
    .tenant_parameter("tenant")
    .resource(move || orders.clone())
    .register(&plugin.runtime())?;
App::new()
    .runtime_config(runtime_config)
    .plugin(SessionPlugin::with_backend(sessions))
    .plugin(AuthPlugin::new().with_store(Arc::new(auth_store), accounts.clone()).with_sessions())
    .plugin(FlyAccountPlugin::new(accounts))
    .plugin(plugin)
    .run()
    .await
```

- `auth.default_policy` 默认是 `required`，登录与二次验证入口要写进 `auth.anonymous_paths`（本例是 `/account`），否则未登录的用户连登录页都打不开。
- `totp_key` 是 32 字节密钥（64 个十六进制字符），全部进程用同一把，同一个数据库要一直用同一个值，否则已保存的 TOTP 密钥解不开。生成方式见 [密钥生成](../deploy/README.md#密钥生成)。
- 认证记录存进 `SqlAuthStore`，session 存进共享的 `SessionBackend`：N>1 时进程内的 store 会让登录态按进程分裂，`SessionPlugin::new()` 在带 seeds 的进程里直接拒绝启动。
- 合同与撤销规则见 [Fly 合同](FLY.md#账户与会话) 与 [认证合同](AUTH.md)。

自定义 `SessionBackend` 用 `kxed::plugins::session::async_trait::async_trait`，不必单独依赖 async-trait；日志用 `kxed::tracing`，JSON 用 `kxed::serde_json`。

### 业务表迁移

账户表由 `SeaOrmAccountService::migrate` 建出，订单这类业务表用 SeaORM 的迁移框架管理。facade feature `seaorm-migration`（同时开启某个 `seaorm-*` 数据库 feature）再导出 `kxed::plugins::seaorm::sea_orm_migration`，常用的是 `MigratorTrait`、`MigrationTrait`、`MigrationName` 与 `SchemaManager`。每个迁移有一个唯一名字，`up` 里用 `SchemaManager` 建表；`Migrator::up(&db_or_txn, None)` 在启动时执行，已执行的迁移记在 `seaql_migrations` 表里，重复启动不重做：

```rust
use kxed::plugins::seaorm::sea_orm::Schema;
use kxed::plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed::plugins::seaorm::sea_orm_migration::prelude::*;

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateOrders)]
    }
}

struct CreateOrders;

impl MigrationName for CreateOrders {
    fn name(&self) -> &str {
        "m20261005_000001_create_orders"
    }
}

#[async_trait]
impl MigrationTrait for CreateOrders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(order::Entity)).await
    }
}
```

多个进程同时启动时迁移要串行：

| 数据库 | 串行化方式 |
|---|---|
| SQLite 文件库 | 迁移放进 `SqliteTransactionMode::Immediate` 事务，第一个进程持有写锁完成迁移，其余进程排队后看到迁移已记录 |
| PostgreSQL、MySQL、TiDB | 应用用 advisory lock，或在部署前跑一次性的迁移任务 |

迁移在注册 plugin 之前执行，所以要先有连接池。`DatabaseConfig::connect()` 按 `database` 配置建池，与 `SeaOrmPlugin` 用同一套参数（含归还检查与语句期限，不含健康探测与 graceful close），并在 `database.startup_timeout` 内重试多进程同时首次切 WAL 时的 SQLite BUSY 与 LOCKED。fly-tenant 的 `src/db/` 在同一个 IMMEDIATE 事务里依次执行 `SeaOrmAccountService::migrate` 与 `Migrator::up`。

## 下一步

| 接下来要做的事 | 读这一份 |
|---|---|
| 登录态、可撤销 token、session 与 JWT 的边界，撤销合同 | [`AUTH.md`](AUTH.md) |
| Resource、Panel、账户 service 的完整合同 | [`FLY.md`](FLY.md) |
| N>1 时页面归址、转发与重挂 | [`LIVECELL.md`](LIVECELL.md) 第 8.2 节 |
| 字段、表格、动作与面板组件 | [`SDUI.md`](SDUI.md) |
| 多进程部署要核对的共享存储与代理设置 | [Livecell 多进程](../deploy/README.md#livecell-多进程) |
