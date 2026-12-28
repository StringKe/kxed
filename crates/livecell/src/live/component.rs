use super::{
    ComponentEvent, EventCtx, LiveError, LiveResult, MountCtx, QueryCtx, StreamItem, StreamSpec,
    Viewer,
};
use crate::runtime::{ProcedureUsage, TopicMessage};
use crate::{BlockSnapshot, HeadTag, RenderCtx, RenderSsr, Script, Style};
use serde_json::Value;
use std::future::Future;

/// 页面组件。异步方法写成 `async fn`，runtime 把组件装进 [`ComponentBox`](super::ComponentBox) 持有。
#[diagnostic::on_unimplemented(
    message = "`{Self}` 不是 Livecell 组件（未实现 `LiveComponent`）",
    label = "为该类型实现 `LiveComponent`（含 `render` 及可选 `mount`/`handle`）",
    note = "Livecell 页面组件需满足 `Send + 'static` 并实现 `LiveComponent`"
)]
pub trait LiveComponent: Send + 'static {
    fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> impl Future<Output = LiveResult> + Send {
        async { Ok(()) }
    }

    /// `<title>` 的内容。返回 `None` 时首屏回落到请求路径。
    /// 同步取值：mount 之后才被读一次，异步取数请在 `mount` 里做完再存进组件。
    fn title(&self) -> Option<String> {
        None
    }

    /// 页头主标题。与 `title` 分开是因为浏览器标签要带站点后缀，页头不带。
    fn heading(&self) -> Option<String> {
        None
    }

    fn subheading(&self) -> Option<String> {
        None
    }

    /// 面包屑里上一级记录页的名称，页面 mount 取回记录后才有；`None` 时外壳保留按路由拼的通用名。
    fn parent_label(&self) -> Option<String> {
        None
    }

    /// 面包屑末段的文字，`None` 时用 `heading`。上一段已是资源名时可只写动作，如新建页的「新建」。
    fn breadcrumb_label(&self) -> Option<String> {
        None
    }

    /// 首屏响应的 HTTP 状态码，缺省 200。页面不存在这类整页结论返回 404，爬虫与监控才不把它当成正常页面。
    /// 页面仍照常挂载并带着会话，只有首屏响应的状态码变化；不在 400 到 599 之间的值按 200 处理。
    fn status(&self) -> Option<u16> {
        None
    }

    /// 页面声明的 `<head>` 标签（description、canonical、Open Graph、JSON-LD 等）。
    /// 同步取值：mount 之后随 [`PageChrome`](super::PageChrome) 抓一次，在 [`Layout::document`](crate::Layout::document) 中合并到站点默认 head，同名标签自动覆盖站点默认值。
    fn head(&self) -> Vec<HeadTag> {
        Vec::new()
    }

    /// 覆盖站点默认的服务端推送通道；返回 `None` 时沿用 `Layout` / `LivecellConfig` 默认值。
    fn push_transport(&self) -> Option<crate::PushTransport> {
        None
    }

    /// 内页事件返回 `LiveError::forbidden` 时，是否由外层 Fly `PanelPage` 清空本内页并改为渲染 `ResultView::forbidden`（默认 `false`）。
    fn should_clear_on_forbidden_event(&self) -> bool {
        false
    }

    /// 只渲染的页面不必实现；浏览器发来的事件按未知 target 拒绝。
    fn event(
        &mut self,
        event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        async move {
            Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )))
        }
    }

    /// 接收 `LivecellRuntime::publish` 发到本页订阅 topic 的消息，在页锁内按本页 viewer 执行，返回后整页重渲染。
    /// 不实现它的页面收到消息时什么也不做；返回 `LiveError::forbidden` 时本页被摘除。
    fn info(
        &mut self,
        _message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        ctx.skip_render();
        async { Ok(()) }
    }

    /// 本页此刻应有的流，按 key 区分。runtime 在 mount、每次事件与每次 `on_stream` 之后重新计算并对账：新 key 启动，消失的 key 停止，仍在的 key 不重启。
    /// 决定流内容的参数（租户、记录 id）要写进 key，参数变化才会重建流。
    fn streams(&self) -> Vec<StreamSpec> {
        Vec::new()
    }

    /// 接收本页流的元素，与 `info` 同样在页锁内执行。中间有元素丢了时不调用它，浏览器重挂整页，组件在 `mount` 里重新取快照。
    fn on_stream(
        &mut self,
        _item: StreamItem,
        ctx: &mut EventCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        ctx.skip_render();
        async { Ok(()) }
    }

    /// 授权先于 query 的调用，避免创建查询 future 时就触发未授权的 service 操作。
    /// 拒绝时返回 `LiveError::forbidden`。
    fn authorize_query(&mut self, _viewer: &Viewer) -> impl Future<Output = LiveResult> + Send {
        async { Ok(()) }
    }

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        _ctx: &'a mut QueryCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        async { Err(LiveError::not_found("query is not supported")) }
    }

    /// 返回本次同步渲染的内容。可直接返回 `view!`、带上下文的 Schema 或多个视图组成的元组。
    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a;

    /// 可选：返回当前视图的 `BlockSnapshot`，启用服务端 `BlockArena` 双缓冲 Diff 与 `Effect::Patch` 增量下发。
    fn snapshot(&self, _ctx: RenderCtx<'_>) -> Option<BlockSnapshot> {
        None
    }

    fn schema_state(&self) -> Value {
        Value::Null
    }

    fn styles(&self) -> Vec<Style> {
        Vec::new()
    }

    fn scripts(&self) -> Vec<Script> {
        Vec::new()
    }

    fn drop_component(&mut self) -> impl Future<Output = LiveResult> + Send {
        async { Ok(()) }
    }

    /// 只需补写 mount 之后才出现的字面量名字：`Schema::bind`、`Action::run` 与字段 `remote` 在注册页面时已随一次初始渲染自动登记。
    /// `LivecellPlugin::build` 按描述核对存在性与 kind，不符启动失败。
    fn procedure_uses() -> Vec<(&'static str, ProcedureUsage)>
    where
        Self: Sized,
    {
        Vec::new()
    }
}
