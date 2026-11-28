//! Event：发布一次，三个订阅者各自执行，页面列出每个订阅者留下的执行记录。

use super::Demo;
use crate::live::{attach, Backend, Live, PageKey};
use futures_util::stream;
use kxed::plugins::livecell::elements::{HtmlDiv, HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::tokio::time::{interval_at, sleep, Instant};
use std::time::Duration;

const FILE: &str = include_str!("backend_event.rs");

pub const DEMOS: &[Demo] = &[Demo::backend("event/fan-out", FILE, |backend| {
    ComponentBox::new(FanOut::new(backend))
})];

// demo: event/fan-out
#[event]
struct DocRead {
    id: u64,
    path: String,
}

/// 默认订阅：只在发布它的进程执行一次。
#[on(DocRead)]
async fn tally(ctx: &AppCtx, event: DocRead) -> Result<(), AppErr> {
    let journal = &ctx.require_state::<Live>()?.journal;
    let total = journal.count_view();
    journal.record(event.id, "tally", format!("全站累计第 {total} 次阅读"));
    Ok(())
}

#[on(DocRead)]
async fn recent(ctx: &AppCtx, event: DocRead) -> Result<(), AppErr> {
    sleep(Duration::from_millis(400)).await;
    let journal = &ctx.require_state::<Live>()?.journal;
    journal.record(
        event.id,
        "recent",
        format!("把 {} 记进最近阅读", event.path),
    );
    Ok(())
}

/// `every_process`：集群里每个进程各执行一次，适合进程内缓存失效这类事。
#[on(DocRead, every_process)]
async fn audit(ctx: &AppCtx, event: DocRead) -> Result<(), AppErr> {
    sleep(Duration::from_millis(800)).await;
    let journal = &ctx.require_state::<Live>()?.journal;
    journal.record(event.id, "audit", "本进程写了一条审计日志".to_owned());
    Ok(())
}
// end

const SUBSCRIBERS: usize = 3;

struct FanOut {
    backend: Backend,
    page: PageKey,
    published: Vec<u64>,
    /// 还要轮询几次执行记录；订阅者异步执行，页面据此在它们都留下记录后停止轮询。
    polls: u32,
    notice: Option<String>,
}

impl FanOut {
    fn new(backend: &Backend) -> Self {
        Self {
            page: backend.live.page(),
            backend: backend.clone(),
            published: Vec::new(),
            polls: 0,
            notice: None,
        }
    }
}

impl LiveComponent for FanOut {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "fan_out_publish" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.notice = None;
        if let Err(refusal) = self.backend.live.events.admit(self.page) {
            self.notice = Some(refusal.message());
            return Ok(());
        }
        let id = self.backend.live.journal.next_event();
        let path = "/docs/guide/events".to_owned();
        self.backend
            .app
            .call(|app| async move { app.emit(DocRead { id, path }).await })
            .await?;
        self.published.insert(0, id);
        self.published.truncate(3);
        self.polls = 20;
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        if self.polls == 0 {
            return Vec::new();
        }
        let start = Instant::now() + Duration::from_millis(300);
        let beats = stream::unfold(
            interval_at(start, Duration::from_millis(300)),
            |mut clock| async move {
                clock.tick().await;
                Some((Ok(json!("poll")), clock))
            },
        );
        vec![StreamSpec::new("fan_out_poll", beats)]
    }

    async fn on_stream(&mut self, _item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        let entries = self.backend.live.journal.of(&self.published);
        let settled = self.published.first().is_some_and(|id| {
            entries.iter().filter(|entry| entry.event == *id).count() >= SUBSCRIBERS
        });
        self.polls = if settled {
            0
        } else {
            self.polls.saturating_sub(1)
        };
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let entries = self.backend.live.journal.of(&self.published);
        let oldest = self.backend.live.journal.oldest();
        let notice = self
            .notice
            .as_deref()
            .map(|text| ctx.render(Alert::warning(text)))
            .unwrap_or_default();
        let body = if self.published.is_empty() {
            HtmlP::new()
                .class("site-live-empty")
                .child(Html::text(
                    "点击按钮发布一次 DocRead 事件，观察三个独立订阅者按各自耗时异步回报。",
                ))
                .to_html()
        } else {
            let events = self.published.iter().map(|id| {
                let rows = entries
                    .iter()
                    .filter(|entry| entry.event == *id)
                    .map(|entry| {
                        HtmlDiv::new()
                            .class("site-live-row")
                            .child(ctx.render(Badge::make(entry.handler).color(Color::Primary)))
                            .child(
                                HtmlP::new()
                                    .class("site-live-note")
                                    .child(Html::text(&entry.detail))
                                    .to_html(),
                            )
                            .to_html()
                    });
                let done = entries
                    .iter()
                    .filter(|entry| entry.event == *id)
                    .count()
                    .min(SUBSCRIBERS);
                let waiting = SUBSCRIBERS - done;
                let expired = oldest.is_some_and(|first| *id < first);
                let state = if waiting == 0 {
                    "三个订阅者都已执行".to_owned()
                } else if expired {
                    "执行记录已被全站后来的发布挤出，只保留最近的记录".to_owned()
                } else {
                    format!("还有 {waiting} 个订阅者没执行")
                };
                HtmlDiv::new()
                    .class("site-live-item site-live-group")
                    .child(
                        HtmlP::new()
                            .class("site-live-group-head")
                            .child(Html::text(&format!("事件 #{id}：{state}")))
                            .to_html(),
                    )
                    .children(rows)
                    .to_html()
            });
            HtmlDiv::new()
                .class("site-live-list")
                .children(events)
                .to_html()
        };
        let action = HtmlDiv::new()
            .class("site-live-actions")
            .child(
                ctx.render(
                    Button::make("发布一次 DocRead")
                        .action("fan_out_publish")
                        .primary(),
                ),
            )
            .to_html();
        Html::fragment([action, notice, body, attach()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demos::harness::booted;
    use kxed::plugins::livecell::Viewer;
    use std::collections::BTreeSet;

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn one_publish_runs_all_three_subscribers_and_the_page_lists_their_records() {
        let site = booted().await;
        let mut page = site
            .runtime
            .test("/docs/guide/events", Viewer::anonymous())
            .await
            .expect("mounts");
        page.call("fan_out_publish", []).await.expect("published");
        site.app
            .wait_until("every subscriber recorded its run", |_| {
                site.live.journal.of(&[1]).len() == SUBSCRIBERS
            })
            .await;
        let handlers: BTreeSet<_> = site
            .live
            .journal
            .of(&[1])
            .iter()
            .map(|entry| entry.handler)
            .collect();
        assert_eq!(handlers, BTreeSet::from(["audit", "recent", "tally"]));
        // 再触发一次渲染，页面按事件编号列出三条记录。
        page.call("fan_out_publish", []).await.expect("published");
        page.assert_see("事件 #1：三个订阅者都已执行");
        page.assert_see("全站累计第 1 次阅读");
        site.app.shutdown().await.expect("stops");
    }
}
