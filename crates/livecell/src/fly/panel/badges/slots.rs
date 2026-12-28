//! 一张 Panel 页面上的角标状态：哪些条目要取数、各自订阅的 topic 与最近一次的计数。取数在 mount、合并窗口结束与定时流里完成，render 只把计数挂到导航副本上。
//! topic 信号不直接取数：同一页同一 topic 在窗口内的多条信号只在窗口结束时取一次，业务每秒多次 publish 不会被放大成每页每条一次查询。

use super::PanelBadge;
use super::count::{count_all, count_jobs};
use crate::fly::ResourceRoutes;
use crate::fly::panel::Shared;
use crate::sdui::{
    Color, EventCtx, Language, Link, MessageArg, MountCtx, MountReason, NavigationBadge,
    Notification, ResolvedNavigation, StreamSpec, TopicMessage, Viewer,
};
use futures_util::stream;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

/// mount 期异步取数的 `load_async` key，`$fly-` 前缀避开内层页面自己的 key。
const LOADED: &str = "$fly-badges.loaded";
/// 定时重取的流 key。
const POLL: &str = "$fly-badges.poll";
/// 合并窗口结束的一次性流 key 前缀，后接 topic。
const FLUSH: &str = "$fly-badges.flush:";

struct Slot {
    badge: Arc<PanelBadge>,
    /// 绑定路由参数后的条目地址，与已解析导航里的条目地址一致。
    path: String,
    label: String,
    topic: Option<String>,
    /// 读不到或还没取到时为 `None`：不显示角标，也不把故障显示成 0。
    value: Option<u64>,
    /// 当前合并窗口里收到过信号，窗口结束时重取。
    dirty: bool,
}

pub(in crate::fly::panel) struct Badges {
    slots: Vec<Slot>,
    limit: Duration,
    /// 开着合并窗口的 topic。窗口在页锁内开、在页锁内结束，同一 topic 不会有两次取数同时进行。
    windows: BTreeSet<String>,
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
                    dirty: false,
                })
            })
            .collect();
        (!slots.is_empty()).then_some(Self {
            slots,
            limit: shared.deadlines.navigation,
            windows: BTreeSet::new(),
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
        if let Ok(values) = serde_json::from_value::<Vec<Option<u64>>>(message.payload.clone())
            && values.len() == self.slots.len()
        {
            for (slot, value) in self.slots.iter_mut().zip(values) {
                slot.value = value;
            }
        }
        true
    }

    /// 有条目订阅了这个 topic。
    pub(in crate::fly::panel) fn wants(&self, topic: &str) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.topic.as_deref() == Some(topic))
    }

    /// 一条变化信号：只把订阅它的条目记为待取。这个 topic 没有开着的窗口时开一个，窗口长度取这些条目里最短的 `coalesce_within`，结束时由 [`Self::flush`] 一次取完。
    pub(in crate::fly::panel) fn signal(&mut self, topic: &str, ctx: &mut EventCtx<'_>) {
        let mut window = None::<Duration>;
        for slot in &mut self.slots {
            if slot.topic.as_deref() == Some(topic) {
                slot.dirty = true;
                let own = slot.badge.coalesce;
                window = Some(window.map_or(own, |current| current.min(own)));
            }
        }
        let Some(window) = window else {
            return;
        };
        if self.windows.insert(topic.to_string()) {
            let close = stream::once(async move {
                tokio::time::sleep(window).await;
                Ok(Value::Null)
            });
            ctx.start_stream(StreamSpec::new(format!("{FLUSH}{topic}"), close));
        }
    }

    pub(in crate::fly::panel) fn is_flush(key: &str) -> bool {
        key.starts_with(FLUSH)
    }

    pub(in crate::fly::panel) fn is_poll(key: &str) -> bool {
        key == POLL
    }

    /// 合并窗口流到达时先释放窗口占位，避免后续权限校验临时失败导致该 topic 永久锁死。
    pub(in crate::fly::panel) fn close_window(&mut self, key: &str) {
        if let Some(topic) = key.strip_prefix(FLUSH) {
            self.windows.remove(topic);
        }
    }

    /// 合并窗口结束：重取窗口里收到过信号的条目，提醒按窗口前后的差值弹一次。返回 `false` 时不是合并窗口的流。
    /// `navigation` 是结束时复核过的导航；之后再到的信号开下一个窗口，最终值因此总是新的。
    pub(in crate::fly::panel) async fn flush(
        &mut self,
        key: &str,
        navigation: &ResolvedNavigation,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        let Some(topic) = key.strip_prefix(FLUSH) else {
            return false;
        };
        self.windows.remove(topic);
        self.realtime(navigation, ctx, |slot| {
            slot.dirty && slot.topic.as_deref() == Some(topic)
        })
        .await;
        for slot in &mut self.slots {
            if slot.topic.as_deref() == Some(topic) {
                slot.dirty = false;
            }
        }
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
            if let (true, Some(before), Some(after)) = (slot.badge.alert, before, slot.value)
                && after > before
            {
                alert(ctx, slot, after - before, after);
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
