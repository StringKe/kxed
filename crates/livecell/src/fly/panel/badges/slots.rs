//! 一张 Panel 页面上的角标状态：哪些条目要取数、各自订阅的 topic 与最近一次的计数。取数在 mount、topic 消息与定时流里完成，render 只把计数挂到导航副本上。

use super::PanelBadge;
use crate::fly::panel::Shared;
use crate::fly::ResourceRoutes;
use crate::sdui::{
    Color, EventCtx, Language, Link, MessageArg, MountCtx, MountReason, NavigationBadge,
    Notification, ResolvedNavigation, StreamSpec, TopicMessage, Viewer, WarnWindow,
};
use futures_util::{stream, StreamExt};
use serde_json::Value;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::time::timeout;

/// mount 期异步取数的 `load_async` key，`$fly-` 前缀避开内层页面自己的 key。
const LOADED: &str = "$fly-badges.loaded";
/// 定时重取的流 key。
const POLL: &str = "$fly-badges.poll";
/// 同时进行的计数查询上限，与 Resource 可见性裁决同一个并发预算。
const CONCURRENCY: usize = crate::fly::AUTHORIZE_CONCURRENCY;

/// 计数来源故障时每次进入页面都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

struct Slot {
    badge: Arc<PanelBadge>,
    /// 绑定路由参数后的条目地址，与已解析导航里的条目地址一致。
    path: String,
    label: String,
    topic: Option<String>,
    /// 读不到或还没取到时为 `None`：不显示角标，也不把故障显示成 0。
    value: Option<u64>,
}

pub(in crate::fly::panel) struct Badges {
    slots: Vec<Slot>,
    limit: Duration,
}

impl Badges {
    /// 只给登录的 viewer，只收侧栏里可见的条目。首次进入与换页时计数放进 `load_async`，首屏不等；重挂时直接取完。
    pub(in crate::fly::panel) async fn mount(
        shared: &Shared,
        ctx: &mut MountCtx<'_>,
        navigation: &ResolvedNavigation,
        language: &Language,
    ) -> Option<Self> {
        let viewer = ctx.viewer().clone();
        let mut badges = Self::visible(shared, &viewer, navigation, language, |name| {
            ctx.param(name)
        })?;
        for topic in badges.slots.iter().filter_map(|slot| slot.topic.clone()) {
            ctx.subscribe(topic);
        }
        if ctx.reason() == MountReason::Remount {
            badges.refresh(&viewer, |_| true).await;
        } else {
            let (jobs, limit) = (badges.jobs(|_| true), badges.limit);
            ctx.load_async(LOADED, count_all(jobs, viewer, limit));
        }
        Some(badges)
    }

    /// 原生 HTTP 页面没有 Livecell 连接：渲染外壳时取一次，直接挂到导航上。
    pub(in crate::fly::panel) async fn snapshot<'a>(
        shared: &Shared,
        viewer: &Viewer,
        navigation: &ResolvedNavigation,
        language: &Language,
        param: impl Fn(&str) -> Option<&'a str>,
    ) -> ResolvedNavigation {
        let Some(mut badges) = Self::visible(shared, viewer, navigation, language, param) else {
            return navigation.clone();
        };
        badges.refresh(viewer, |_| true).await;
        badges.decorate(navigation)
    }

    fn visible<'a>(
        shared: &Shared,
        viewer: &Viewer,
        navigation: &ResolvedNavigation,
        language: &Language,
        param: impl Fn(&str) -> Option<&'a str>,
    ) -> Option<Self> {
        if !viewer.is_authenticated() {
            return None;
        }
        let slots: Vec<Slot> = shared
            .entries
            .iter()
            .filter_map(|entry| {
                let badge = entry.badge.clone()?;
                let label = entry.label.as_ref()?.text(language);
                let path = ResourceRoutes::new(&entry.path).bind_with(&param)?.index();
                navigation.has_path(&path).then(|| Slot {
                    topic: badge.topic.as_ref().and_then(|topic| topic(viewer)),
                    badge,
                    path,
                    label,
                    value: None,
                })
            })
            .collect();
        (!slots.is_empty()).then_some(Self {
            slots,
            limit: shared.deadlines.navigation,
        })
    }

    /// 定时重取的流：取所有配了间隔的条目里最短的一个，到期重取这些条目。
    pub(in crate::fly::panel) fn stream(&self) -> Option<StreamSpec> {
        let every = self
            .slots
            .iter()
            .filter_map(|slot| slot.badge.refresh_every)
            .min()?;
        let ticks = stream::unfold((), move |()| async move {
            tokio::time::sleep(every).await;
            Some((Ok(Value::Null), ()))
        });
        Some(StreamSpec::new(POLL, ticks))
    }

    /// mount 期异步取数的结果。返回 `false` 时消息不属于角标。
    pub(in crate::fly::panel) fn loaded(&mut self, message: &TopicMessage) -> bool {
        if !message.topic.is_empty() || !message.is(LOADED) {
            return false;
        }
        if let Ok(values) = serde_json::from_value::<Vec<Option<u64>>>(message.payload.clone()) {
            if values.len() == self.slots.len() {
                for (slot, value) in self.slots.iter_mut().zip(values) {
                    slot.value = value;
                }
            }
        }
        true
    }

    /// 有条目订阅了这个 topic 时重取这些条目并返回 `true`。`navigation` 是本次消息复核后的导航：条目已被收回时清空计数，不再取数。
    pub(in crate::fly::panel) async fn info(
        &mut self,
        message: &TopicMessage,
        navigation: &ResolvedNavigation,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        if !self
            .slots
            .iter()
            .any(|slot| slot.topic.as_deref() == Some(message.topic.as_str()))
        {
            return false;
        }
        let topic = message.topic.clone();
        self.realtime(navigation, ctx, |slot| {
            slot.topic.as_deref() == Some(topic.as_str())
        })
        .await;
        true
    }

    /// 定时流的一拍。返回 `false` 时不是角标的流。
    pub(in crate::fly::panel) async fn tick(
        &mut self,
        key: &str,
        navigation: &ResolvedNavigation,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        if key != POLL {
            return false;
        }
        self.realtime(navigation, ctx, |slot| slot.badge.refresh_every.is_some())
            .await;
        true
    }

    /// 把计数挂到导航副本上，render 用它代替原导航。
    pub(in crate::fly::panel) fn decorate(
        &self,
        navigation: &ResolvedNavigation,
    ) -> ResolvedNavigation {
        let mut decorated = navigation.clone();
        for slot in &self.slots {
            let Some(text) = slot.value.and_then(|value| slot.badge.text(value)) else {
                continue;
            };
            let mut badge = NavigationBadge::make(text).color(slot.badge.color);
            if slot.badge.dot {
                badge = badge.dot();
            }
            decorated.set_badge(&slot.path, badge);
        }
        decorated
    }

    /// 实时更新：重取选中的条目，已被收回的条目清空；计数比上次大且条目要提醒时在本页弹出提醒。
    async fn realtime(
        &mut self,
        navigation: &ResolvedNavigation,
        ctx: &mut EventCtx<'_>,
        select: impl Fn(&Slot) -> bool,
    ) {
        let viewer = ctx.viewer().clone();
        let before: Vec<Option<u64>> = self.slots.iter().map(|slot| slot.value).collect();
        for slot in &mut self.slots {
            if !navigation.has_path(&slot.path) {
                slot.value = None;
            }
        }
        self.refresh(&viewer, |slot| {
            select(slot) && navigation.has_path(&slot.path)
        })
        .await;
        for (slot, before) in self.slots.iter().zip(before) {
            if let (true, Some(before), Some(after)) = (slot.badge.alert, before, slot.value) {
                if after > before {
                    alert(ctx, slot, after - before, after);
                }
            }
        }
    }

    async fn refresh(&mut self, viewer: &Viewer, select: impl Fn(&Slot) -> bool) {
        let jobs = self.jobs(select);
        let counted = count_jobs(jobs, viewer.clone(), self.limit).await;
        for (index, value) in counted {
            self.slots[index].value = value;
        }
    }

    fn jobs(&self, select: impl Fn(&Slot) -> bool) -> Vec<(usize, Arc<PanelBadge>)> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| select(slot))
            .map(|(index, slot)| (index, slot.badge.clone()))
            .collect()
    }
}

/// `load_async` 的结果按条目顺序排好，未取的位置是 `None`。
async fn count_all(
    jobs: Vec<(usize, Arc<PanelBadge>)>,
    viewer: Viewer,
    limit: Duration,
) -> Vec<Option<u64>> {
    let size = jobs.len();
    let mut values = vec![None; size];
    for (index, value) in count_jobs(jobs, viewer, limit).await {
        values[index] = value;
    }
    values
}

async fn count_jobs(
    jobs: Vec<(usize, Arc<PanelBadge>)>,
    viewer: Viewer,
    limit: Duration,
) -> Vec<(usize, Option<u64>)> {
    stream::iter(jobs)
        .map(|(index, badge)| {
            let viewer = viewer.clone();
            async move { (index, bounded(&badge, viewer, limit).await) }
        })
        .buffer_unordered(CONCURRENCY)
        .collect()
        .await
}

/// 失败与超时都按读不到处理并记一条合并后的 warn；原文可能带连接信息，不进页面。
async fn bounded(badge: &PanelBadge, viewer: Viewer, limit: Duration) -> Option<u64> {
    let error = match timeout(limit, (badge.count)(viewer)).await {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(error)) => error.to_string(),
        Err(_) => "timed out".to_string(),
    };
    if let Some(suppressed) = FAILURES.admit() {
        tracing::warn!(target: "kxed::livecell", %error, suppressed, "Fly panel badge count unavailable");
    }
    None
}

fn alert(ctx: &mut EventCtx<'_>, slot: &Slot, added: u64, count: u64) {
    let args = [
        ("label", MessageArg::Text(slot.label.clone())),
        ("added", MessageArg::Number(added as f64)),
        ("count", MessageArg::Number(count as f64)),
    ];
    let title = crate::fly::i18n::text(ctx, "fly-badge-alert", &args);
    let open = crate::fly::i18n::text(ctx, "fly-badge-alert-open", &[]);
    let color = slot.badge.color;
    // 新事项不是错误：红色角标也只用警告级，不出错误图标，也不打断读屏。
    let notification = if color == Color::Danger || color == Color::Warning {
        Notification::warning(title)
    } else if color == Color::Success {
        Notification::success(title)
    } else {
        Notification::info(title)
    };
    notification
        .persistent()
        .action_html(Link::make(open, slot.path.clone()).render_to_string())
        .send(ctx);
}
