//! Panel 仪表盘页：每块卡片在进入页面、刷新与重试时各自取数，结果按卡片落成就绪、无数据、读取失败、无权、不存在或过期，一块卡片失败或超时时其余卡片照常显示读数；render 只用取好的数据同步组装 SDUI widget。

mod context;
mod fetch;
mod filters;
mod hooks;
mod page;
mod slot;
mod table_widget;
mod table_widget_column;
#[cfg(test)]
pub(crate) mod tests;

pub use context::DashboardLoadCtx;
pub use filters::{ACTION_FILTER_APPLY, ACTION_FILTER_RESET, DashboardFilters, FILTER_FIELD_ROOT};
pub use page::{
    ACTION_REFRESH, ACTION_RETRY, DashboardPage, WIDGET_LOAD_CONCURRENCY, WIDGET_LOAD_TIMEOUT,
    WIDGET_ROUND_TIMEOUT,
};
pub use table_widget::{TableCard, TableWidget};
pub use table_widget_column::{TableWidgetAlign, TableWidgetColumn};

use crate::fly::{RefreshPolicy, ResourceError};
use crate::sdui::panel::HelpAction;
use crate::sdui::{
    ComponentFuture, Link, PageLanguage, PreEscaped, Schema, Stat, StatWidget, Viewer, Widget,
};
use std::any::Any;
use std::fmt::Display;
use std::future::Future;
use std::marker::PhantomData;
use std::time::{Duration, SystemTime};

/// 仪表盘页的契约：页面名字、导航图标与卡片清单。与 `ResourceContract` 一样由 Panel 的工厂在每次进入页面时构造一份。
pub trait DashboardContract: Send + Sync + 'static {
    /// 导航条目、页头与 `<title>` 的名字，按 page 语言取；与 `ResourceContract::localized_label` 同名同义。
    fn localized_label(page: &impl PageLanguage) -> String;

    /// Panel 侧栏条目的图标，与 `ResourceContract::icon`、`Label::icon` 同名同义；缺省没有，桌面折叠后显示名字首字。
    fn icon() -> Option<PreEscaped<String>> {
        None
    }

    /// 页头下方的说明，例如统计口径与时间范围；缺省没有。
    fn description(_page: &impl PageLanguage) -> Option<String> {
        None
    }

    /// 宽屏（75rem 起）卡片栅格固定的列数；平板 2 列、手机 1 列。缺省 `None` 按卡片最小宽度自动排布，一卡一指标的统计页常设 3，每张 `StatWidget` 写 `column_span(1u8)`（缺省占整行）。
    fn columns() -> Option<u16> {
        None
    }

    /// 页头刷新按钮的文案。缺省返回内置多语言「刷新」按钮；不需要刷新按钮时覆写返回 `None`。
    fn refresh_label(page: &impl PageLanguage) -> Option<String> {
        Some(crate::fly::i18n::text(page, "fly-refresh", &[]))
    }

    /// 每块卡片从开始取数算起的期限，到期的卡片显示加载超时并带重试；缺省 `WIDGET_LOAD_TIMEOUT`。
    fn load_timeout() -> Duration {
        WIDGET_LOAD_TIMEOUT
    }

    /// 本页同时在途的卡片取数上限，0 按 1 计；缺省 `WIDGET_LOAD_CONCURRENCY`。上限按页面计，不是全进程的。
    fn load_concurrency() -> usize {
        WIDGET_LOAD_CONCURRENCY
    }

    /// 一轮取数从开始算起的期限，到期时在途与还没开始的卡片显示加载超时；缺省 `WIDGET_ROUND_TIMEOUT`。
    /// `Panel::dashboard` 取它与 `LivecellLimits::command_timeout` 的一半中较小的一个，导航裁决与渲染总有余量。
    fn round_timeout() -> Duration {
        WIDGET_ROUND_TIMEOUT
    }

    /// 可选的页头帮助/使用说明弹窗入口；缺省 `None`。
    fn help_action(&self, _page: &impl PageLanguage) -> Option<HelpAction> {
        None
    }

    /// 页头刷新按钮前的链接，例如按当前筛选导出；每次渲染求值，地址随筛选变化。
    /// `context` 是最近一轮 [`Self::load_context`] 的结果，权限判断放在那里取；首轮取数完成前与取数失败时是空的，此时返回空列表。
    fn header_links(&self, _filters: &DashboardFilters, _context: &DashboardLoadCtx) -> Vec<Link> {
        Vec::new()
    }

    /// 可选的全局筛选栏 Schema（如日期范围、租户、维度）；缺省 `None` 不渲染筛选栏。
    fn filters_schema(&self) -> Option<Schema> {
        None
    }

    /// 全局筛选栏的初始默认值。
    fn default_filters(&self) -> DashboardFilters {
        DashboardFilters::new()
    }

    /// 页面级共享取数上下文：每轮加载（首屏、刷新、筛选变更）只执行一次，结果经 [`DashboardLoadCtx`] 扇出给同页全部卡片。
    fn load_context(
        &self,
        _viewer: &Viewer,
        _filters: &DashboardFilters,
    ) -> impl Future<Output = Result<DashboardLoadCtx, ResourceError>> + Send {
        std::future::ready(Ok(DashboardLoadCtx::empty()))
    }

    /// 页面级自动刷新策略（topic 订阅合并窗口与定时轮询）；缺省 `None` 不开启自动刷新。
    fn refresh_policy(&self) -> Option<RefreshPolicy> {
        None
    }

    fn widgets(&self) -> DashboardWidgets;
}

/// 一块卡片：`load` 按可信 viewer 取出类型化的 `Data`，`build` 用它同步组装 SDUI widget。实现方把 `load` 写成 `async fn`。
pub trait DashboardWidget: Send + Sync + 'static {
    type Data: Send + Sync + 'static;
    type Widget: Widget;

    /// 进入页面、刷新与重试都会调用，租户与行级条件在这里表达。
    /// `Denied` 显示无权，`NotFound` 显示不存在，`Failed` 与 `Unconfirmed` 显示读取失败（原文只进日志），`Invalid` 与 `Conflict` 显示错误自己的文案；这三种失败与加载超时都带重试按钮。
    fn load(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<WidgetData<Self::Data>, ResourceError>> + Send;

    /// 带全局筛选上下文的取数入口；缺省委托给 `load(viewer)`，需要响应仪表盘筛选栏的卡片覆写此方法。
    fn load_with_filters(
        &self,
        viewer: &Viewer,
        _filters: &DashboardFilters,
    ) -> impl Future<Output = Result<WidgetData<Self::Data>, ResourceError>> + Send {
        self.load(viewer)
    }

    /// 带页面级共享 [`DashboardLoadCtx`] 的取数入口；缺省委托给 `load_with_filters`。
    fn load_with_context(
        &self,
        viewer: &Viewer,
        filters: &DashboardFilters,
        _context: &DashboardLoadCtx,
    ) -> impl Future<Output = Result<WidgetData<Self::Data>, ResourceError>> + Send {
        self.load_with_filters(viewer, filters)
    }

    /// 标题、说明与跨度在任何状态下都显示；`data` 只在就绪时是 `Some`，读数只在这时组装。
    fn build(&self, data: Option<&Self::Data>) -> Self::Widget;
}

/// 一次取数的结果。`empty()` 让卡片显示「暂无数据」，与真实的 0 区分。
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetData<T> {
    value: Option<T>,
    updated_at: Option<SystemTime>,
    stale: bool,
}

impl<T> WidgetData<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Some(value),
            updated_at: None,
            stale: false,
        }
    }

    pub fn empty() -> Self {
        Self {
            value: None,
            updated_at: None,
            stale: false,
        }
    }

    /// 读数的取数时间，通常是 `SystemTime::now()`；卡片标题行右侧写「更新于」加这个时刻，按查看者的时区显示到分钟。
    pub fn with_updated_at(mut self, time: SystemTime) -> Self {
        self.updated_at = Some(time);
        self
    }

    /// 为真表示数据源交回的是上一次的结果（缓存或汇总表超期），卡片标记过期。
    pub fn with_stale(mut self, stale: bool) -> Self {
        self.stale = stale;
        self
    }

    fn erase(self) -> WidgetData<Reading>
    where
        T: Send + Sync + 'static,
    {
        WidgetData {
            value: self.value.map(|value| Box::new(value) as Reading),
            updated_at: self.updated_at,
            stale: self.stale,
        }
    }
}

/// 卡片清单，按加入顺序排进栅格。
#[derive(Default)]
pub struct DashboardWidgets(Vec<Box<dyn ErasedWidget>>);

impl DashboardWidgets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn widget(mut self, widget: impl DashboardWidget) -> Self {
        self.0.push(Box::new(widget));
        self
    }

    /// 闭包快捷构造器：免去手写独立 `struct + impl DashboardWidget` 样板。
    pub fn widget_fn<T, W, L, Fut, B>(self, loader: L, builder: B) -> Self
    where
        T: Send + Sync + 'static,
        W: Widget + 'static,
        L: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<WidgetData<T>, ResourceError>> + Send + 'static,
        B: Fn(Option<&T>) -> W + Send + Sync + 'static,
    {
        self.widget(FnWidget {
            loader,
            builder,
            _marker: PhantomData,
        })
    }

    /// KPI 指标卡快捷构造器：5 行内写出带加载态、错误重试与空态壳层的统计数字卡片。每张只有一个指标，占一列，几张并排。
    pub fn stat_fn<V, L, Fut>(self, label: impl Into<String>, loader: L) -> Self
    where
        V: Display + Send + Sync + 'static,
        L: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<WidgetData<V>, ResourceError>> + Send + 'static,
    {
        let label = label.into();
        self.widget_fn(loader, move |value: Option<&V>| {
            let card = StatWidget::make().heading(label.clone()).column_span(1u8);
            match value {
                Some(value) => card.stat(Stat::make(label.clone(), value.to_string())),
                None => card,
            }
        })
    }
}

type FnWidgetMarker<T, W, Fut> = PhantomData<fn() -> (T, W, Fut)>;

struct FnWidget<T, W, L, Fut, B> {
    loader: L,
    builder: B,
    _marker: FnWidgetMarker<T, W, Fut>,
}

impl<T, W, L, Fut, B> DashboardWidget for FnWidget<T, W, L, Fut, B>
where
    T: Send + Sync + 'static,
    W: Widget + 'static,
    L: Fn(Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<WidgetData<T>, ResourceError>> + Send + 'static,
    B: Fn(Option<&T>) -> W + Send + Sync + 'static,
{
    type Data = T;
    type Widget = W;

    fn load(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<WidgetData<Self::Data>, ResourceError>> + Send {
        (self.loader)(viewer.clone())
    }

    fn build(&self, data: Option<&Self::Data>) -> Self::Widget {
        (self.builder)(data)
    }
}

/// 页面按卡片存下的读数；各卡片的 `Data` 类型不同，只有产出它的那块卡片会取回。
type Reading = Box<dyn Any + Send + Sync>;

/// 页面以 `Box<dyn>` 持有卡片，而返回 `impl Future` 的 trait 不能做成 trait object，经这一层装箱。
trait ErasedWidget: Send + Sync + 'static {
    fn load<'a>(
        &'a self,
        viewer: &'a Viewer,
        filters: &'a DashboardFilters,
        context: &'a DashboardLoadCtx,
    ) -> ComponentFuture<'a, Result<WidgetData<Reading>, ResourceError>>;

    fn build(&self, data: Option<&(dyn Any + Send + Sync)>) -> Box<dyn Widget>;
}

impl<W: DashboardWidget> ErasedWidget for W {
    fn load<'a>(
        &'a self,
        viewer: &'a Viewer,
        filters: &'a DashboardFilters,
        context: &'a DashboardLoadCtx,
    ) -> ComponentFuture<'a, Result<WidgetData<Reading>, ResourceError>> {
        Box::pin(async move {
            DashboardWidget::load_with_context(self, viewer, filters, context)
                .await
                .map(WidgetData::erase)
        })
    }

    fn build(&self, data: Option<&(dyn Any + Send + Sync)>) -> Box<dyn Widget> {
        let data = data.and_then(|reading| reading.downcast_ref::<W::Data>());
        Box::new(DashboardWidget::build(self, data))
    }
}
