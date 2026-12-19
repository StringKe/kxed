//! 导航条目上的业务角标：业务声明按 `Viewer` 取数的计数来源与变化信号 topic，Panel 负责取数、订阅、权限裁剪、重绘与计数上升时的提醒。
//! 设计说明见 `docs/design/FLY-NAV-BADGES.md`。

mod count;
mod slots;

pub(super) use slots::Badges;

use super::Panel;
use crate::fly::ResourceError;
use crate::sdui::{Color, ComponentFuture, Viewer};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

type Count =
    Arc<dyn Fn(Viewer) -> ComponentFuture<'static, Result<u64, ResourceError>> + Send + Sync>;
type TopicFor = Arc<dyn Fn(&Viewer) -> Option<String> + Send + Sync>;

/// 定时重取的最短间隔，防止误配成毫秒级把计数查询打成热循环。
const MIN_REFRESH: Duration = Duration::from_secs(5);
const DEFAULT_MAX: u64 = 99;
/// 同一页同一 topic 的信号合并窗口缺省值与下限。
const DEFAULT_COALESCE: Duration = Duration::from_secs(1);
const MIN_COALESCE: Duration = Duration::from_millis(100);

/// 一个导航条目的角标声明，用 [`Panel::badge`] 挂到刚注册的条目上。
#[derive(Clone)]
pub struct PanelBadge {
    pub(super) count: Count,
    pub(super) topic: Option<TopicFor>,
    pub(super) color: Color,
    pub(super) dot: bool,
    pub(super) max: u64,
    pub(super) alert: bool,
    pub(super) refresh_every: Option<Duration>,
    pub(super) coalesce: Duration,
}

impl PanelBadge {
    /// `count` 按传入的管理员取数，按它做租户与行级过滤；`0` 不显示，`Err` 与超时隐藏角标。
    pub fn count<F, Fut>(count: F) -> Self
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<u64, ResourceError>> + Send + 'static,
    {
        Self {
            count: Arc::new(move |viewer| Box::pin(count(viewer))),
            topic: None,
            color: Color::Danger,
            dot: false,
            max: DEFAULT_MAX,
            alert: false,
            refresh_every: None,
            coalesce: DEFAULT_COALESCE,
        }
    }

    /// 数据变化时业务发布的 topic，例如在写入成功后调用 `LivecellRuntime::publish(topic, "changed", json!({}))`。payload 不参与计数。
    pub fn topic(self, topic: impl Into<String>) -> Self {
        let topic = topic.into();
        self.topic_for(move |_| Some(topic.clone()))
    }

    /// 按管理员算 topic，例如按租户分开；返回 `None` 时该管理员不订阅。
    pub fn topic_for(
        mut self,
        topic: impl Fn(&Viewer) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.topic = Some(Arc::new(topic));
        self
    }

    /// 角标颜色，缺省 `Color::Danger`。计数上升的提醒：红色与橙色用警告级，绿色用成功级，其余为普通提醒。
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// 只显示状态点，数字留给读屏与折叠侧栏的名称说明。
    pub fn dot(mut self) -> Self {
        self.dot = true;
        self
    }

    /// 超过 `max` 显示 `max+`，缺省 99。
    pub fn max(mut self, max: u64) -> Self {
        self.max = max.max(1);
        self
    }

    /// 合并窗口结束或定时重取后计数比上次大时，在当前页弹出常驻提醒并带「查看」链接，一个窗口最多弹一次，差值是窗口前后之差。首次进入、换页与重挂不提醒。
    pub fn alert_on_increase(mut self) -> Self {
        self.alert = true;
        self
    }

    /// 同一页同一 topic 的信号合并窗口，缺省 1 秒，短于 100 毫秒按 100 毫秒算。
    /// 第一条信号开窗，窗口内的信号只记下待取，窗口结束时取一次；业务连续 publish 时每页每窗口只查一次。
    pub fn coalesce_within(mut self, window: Duration) -> Self {
        self.coalesce = window.max(MIN_COALESCE);
        self
    }

    /// 按间隔重取，作为没有 topic 或错过推送时的兜底；短于 5 秒按 5 秒算。
    pub fn refresh_every(mut self, every: Duration) -> Self {
        self.refresh_every = Some(every.max(MIN_REFRESH));
        self
    }

    pub(super) fn text(&self, value: u64) -> Option<String> {
        match value {
            0 => None,
            value if value > self.max => Some(format!("{}+", self.max)),
            value => Some(value.to_string()),
        }
    }
}

impl Panel {
    /// 把角标挂到上一次注册调用产生的第一个导航条目上：`resource` 是列表页，`page`、`dashboard`、`fly_page` 是该页本身。
    /// 只注册了隐藏页或还没注册页面时记录警告并忽略。
    pub fn badge(mut self, badge: PanelBadge) -> Self {
        let target = self.last_entry_start.and_then(|start| {
            self.shared.entries[start..]
                .iter_mut()
                .find(|entry| entry.label.is_some())
        });
        match target {
            Some(entry) => entry.badge = Some(Arc::new(badge)),
            None => tracing::warn!(
                target: "kxed::livecell",
                panel = %self.shared.id,
                "Panel::badge called without a navigable page registered just before; badge was ignored"
            ),
        }
        self
    }
}
