//! Panel 仪表盘页：每块卡片在进入页面与刷新时各自取数，结果按卡片落成就绪、无数据、读取失败、无权、
//! 不存在或过期，一块卡片失败时其余卡片照常显示读数；render 只用取好的数据同步组装 SDUI widget。

mod page;
#[cfg(test)]
mod tests;

pub use page::{DashboardPage, ACTION_REFRESH};

use crate::ResourceError;
use kxed_livecell_sdui::{ComponentFuture, PageLanguage, Viewer, Widget};
use serde_json::Value;
use std::future::Future;

/// 仪表盘页的契约：页面名字与卡片清单。与 `ResourceContract` 一样由 Panel 的工厂在每次进入页面时构造一份。
pub trait DashboardContract: Send + Sync + 'static {
    /// 导航条目、页头与 `<title>` 的名字，按 page 语言取。
    fn label(page: &impl PageLanguage) -> String;

    /// 页头下方的说明，例如统计口径与时间范围；缺省没有。
    fn description(_page: &impl PageLanguage) -> Option<String> {
        None
    }

    /// 页头刷新按钮的文案。缺省 `None` 不放按钮，读数只在进入页面时取。
    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        None
    }

    fn widgets(&self) -> DashboardWidgets;
}

/// 一块卡片：`load` 按可信 viewer 取数，`widget` 用取到的数据同步组装 SDUI widget。实现方把 `load` 写成 `async fn`。
pub trait DashboardWidget: Send + Sync + 'static {
    type Widget: Widget;

    /// 进入页面与每次刷新都会调用，租户与行级条件在这里表达。`Denied` 让这块卡片显示无权，
    /// `NotFound` 显示不存在，其余失败显示读取失败；`Failed` 的原文只进日志。
    fn load(
        &self,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<WidgetData, ResourceError>> + Send;

    /// 标题、说明与跨度在任何状态下都显示，读数只在就绪时渲染；非就绪时 `data` 是 `Value::Null`。
    fn widget(&self, data: &Value) -> Self::Widget;
}

/// 一次取数的结果。`empty()` 让卡片显示「暂无数据」，与真实的 0 区分。
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetData {
    value: Option<Value>,
    updated_at: Option<String>,
    stale: bool,
}

impl WidgetData {
    pub fn new(value: Value) -> Self {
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

    /// 读数的取数时间，由应用按产品的时区与格式写好，卡片页脚显示「更新于 …」。
    pub fn with_updated_at(mut self, time: impl Into<String>) -> Self {
        self.updated_at = Some(time.into());
        self
    }

    /// 为真表示数据源交回的是上一次的结果（缓存或汇总表超期），卡片标记过期。
    pub fn with_stale(mut self, stale: bool) -> Self {
        self.stale = stale;
        self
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
}

/// 页面以 `Box<dyn>` 持有卡片，而返回 `impl Future` 的 trait 不能做成 trait object，经这一层装箱。
trait ErasedWidget: Send + Sync + 'static {
    fn load<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<WidgetData, ResourceError>>;

    fn widget(&self, data: &Value) -> Box<dyn Widget>;
}

impl<W: DashboardWidget> ErasedWidget for W {
    fn load<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<WidgetData, ResourceError>> {
        Box::pin(DashboardWidget::load(self, viewer))
    }

    fn widget(&self, data: &Value) -> Box<dyn Widget> {
        Box::new(DashboardWidget::widget(self, data))
    }
}
