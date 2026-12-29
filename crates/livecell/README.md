# kxed-livecell

用 Rust 定义页面和事件处理。服务端生成 HTML，浏览器回传交互并更新页面。

## 快速上手

在[源码仓库](https://github.com/StringKe/kxed)根目录启动[组件示例](../../examples/livecell-foundation/README.md)。

```bash
cargo run --locked -p kxed-example-livecell-foundation
```

打开 [用户列表](http://127.0.0.1:18082/users)，搜索姓名并更改排序，刷新后筛选条件应保留。再直接打开[页面 B](http://127.0.0.1:18082/b)，点「Ping」应出现「from B」，点「Page A」应在当前文档中切换页面。

| 任务 | 入口 |
| --- | --- |
| 跟踪一次交互 | [页面生命周期](docs/LIVECELL.md#7-页面和状态生命周期)、[请求和响应](docs/LIVECELL.md#5-wire-protocol)、[失败恢复](docs/LIVECELL.md#断线与失败恢复) |
| 搭页面 | [表单](docs/SDUI-FORMS.md)、[字段](docs/SDUI-FIELDS.md)、[表格和分页](docs/SDUI-TABLES.md)、[布局](docs/SDUI-LAYOUT.md)、[展示](docs/SDUI-DISPLAY.md)、[图表](docs/SDUI-CHARTS.md)、[设计系统](docs/SDUI-DESIGN.md)、[无障碍](docs/SDUI-ACCESSIBILITY.md) |
| 管账户和权限 | [登录与租户](docs/FLY-GUIDE-DATABASE.md#7-登录账户与租户)、[单点登录](../../docs/how-to/FLY-SSO.md)、[切换应用](docs/FLY.md#侧栏多应用切换器)、[批量过滤](docs/LIVECELL.md#批量检查与过滤候选项)、[失权处理](docs/FLY.md#授权复核与超时收紧) |
| 搭业务后台 | [页面规范](docs/FLY-DESIGN.md)、[资源页](docs/FLY.md#resource-与页面)、[列动作](docs/FLY.md#列表动作列自动桥接与折叠布局)、[审计](docs/FLY.md#操作审计日志页) |
| 处理异步任务 | [通知和推送](docs/LIVECELL.md#10-通知和-realtime)、[文件回收](docs/LIVECELL.md#上传失败时的文件回收)、[多进程部署](docs/LIVECELL.md#8-多进程与部署) |

## 分层与 Feature

| 要做什么 | [kxed](https://crates.io/crates/kxed) 的 feature | 单独使用本包的 feature |
| --- | --- | --- |
| [用组件处理页面事件](docs/LIVECELL.md) | `livecell` | 默认开启 |
| [组装表单、表格或仪表盘](docs/SDUI.md) | `livecell-sdui` | `sdui` |
| [自定义字段、列和卡片](docs/LIVECELL-COMPONENT.md) | `livecell-sdui` | `sdui` |
| [搭建文章后台](docs/FLY-GUIDE.md)，再[接数据库](docs/FLY-GUIDE-DATABASE.md)和[扩展页面](docs/FLY-GUIDE-EXTEND.md) | `livecell-fly` | `fly`，含 `sdui` |
| [接入数据库和账户](docs/FLY.md#可选-seaorm-数据服务) | `livecell-fly-seaorm` | `fly-seaorm`，含 `fly` |
| [直传对象存储](docs/LIVECELL.md#直传对象存储) | `livecell-object-store`，用 `FileUpload` 再启用 `livecell-sdui` | 对象存储适配在 `kxed-plugins` 中 |
| [用 Chrome 测试](docs/LIVECELL.md#浏览器测试驱动) | 另开 `testing` | `testing` |

使用主包时，从 `kxed::plugins::livecell` 导入类型，通过 [LivecellPlugin](../plugins/docs/LIVECELL-HOST.md) 注册路由。独立使用时，从 `kxed_livecell` 导入运行时，从它的 `sdui` 和 `fly` 模块导入组件与后台类型。

```toml
[dependencies]
kxed-livecell = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["sdui"] }
```

使用主包接入数据库时，在 `livecell-fly-seaorm` 之外按数据库选择 `seaorm-sqlite`、`seaorm-postgres` 或 `seaorm-mysql`。独立使用本包时选 `fly-sqlite`、`fly-postgres` 或 `fly-mysql`，各驱动均启用 `fly-seaorm`。

## 测试页面事件

在项目的 `Cargo.toml` 中加入测试依赖。

```toml
[dev-dependencies]
tokio = { version = "1", features = ["macros", "rt"] }
```

在项目的 `tests` 目录新建 `counter.rs`，写入下方代码后执行 `cargo test --test counter`。测试在进程内触发点击，检查服务端返回的 HTML。

<!-- 不编译：作为独立项目的集成测试运行，依赖 Tokio 测试宏 -->
```rust,ignore
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellRuntime,
    RenderCtx, RenderSsr, Viewer, view,
};

#[derive(Default)]
struct Counter(u32);

impl LiveComponent for Counter {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "inc" => Ok(self.0 += 1),
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <section>
                <p>{format!("计数 {}", self.0)}</p>
                <button type="button" data-livecell-click="inc">"+1"</button>
            </section>
        }
    }
}

#[tokio::test]
async fn increment() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = LivecellRuntime::default();
    runtime.page("/", Counter::default)?;
    let mut page = runtime.test("/", Viewer::anonymous()).await?;
    page.call("inc", []).await?;
    page.assert_no_errors().assert_see("计数 1");
    Ok(())
}
```

## 文档与验证

先用[组件测试驱动](docs/LIVECELL.md#组件测试驱动)核对事件回执、渲染和拒绝路径。需要检查焦点、弹层或断线重连时，按[浏览器测试驱动](docs/LIVECELL.md#浏览器测试驱动)运行 Chrome。内置脚本和样式的来源见[浏览器依赖](assets/vendor/README.md)。页面支持的最低浏览器版本见[浏览器要求](docs/LIVECELL.md#浏览器要求)。

以下命令在源码仓库根目录执行。前两项分别覆盖[内存目录过滤](src/live/viewer/tests.rs)与[面板失权](src/fly/panel/tests/revocation.rs)。

```bash
cargo test --locked -p kxed-livecell --lib viewer_batch_filters_memory_catalog_items
cargo test --locked -p kxed-livecell --features fly --lib panel::tests::revocation
cargo test --locked -p kxed-livecell --no-default-features
cargo test --locked -p kxed-livecell --all-features
```
