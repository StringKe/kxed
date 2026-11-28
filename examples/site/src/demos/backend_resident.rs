//! Resident：每个特性一个点赞计数器，同一个 key 全站只有一个 owner 在改它，所以计数不会因并发丢失。

use super::Demo;
use crate::live::{attach, Backend, PageKey};
use futures_util::stream;
use kxed::plugins::livecell::elements::{HtmlDiv, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::tokio::time::{interval_at, Instant};
use std::collections::BTreeMap;
use std::time::Duration;

const FILE: &str = include_str!("backend_resident.rs");

pub const DEMOS: &[Demo] = &[Demo::backend("resident/likes", FILE, |backend| {
    ComponentBox::new(LikeBoard::new(backend))
})];

// demo: resident/likes
/// 每个 Resident 实例是一个特性：key 就是特性名，全集群同一时刻只有一个实例。
struct Likes {
    count: u64,
}

#[derive(Serialize, Deserialize)]
struct Like;

#[derive(Serialize, Deserialize)]
struct Total;

#[resident(name = "site.likes")]
impl Resident for Likes {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Likes { count: 0 })
    }
}

#[handles]
impl Handles<Like> for Likes {
    type Reply = u64;

    async fn handle(&mut self, _: Like, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.count += 1;
        Ok(self.count)
    }
}

#[handles]
impl Handles<Total> for Likes {
    type Reply = u64;

    async fn handle(&mut self, _: Total, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        Ok(self.count)
    }
}
// end

const FEATURES: [(&str, &str); 6] = [
    ("presence", "在线人数"),
    ("task", "后台任务"),
    ("event", "事件"),
    ("cron", "定时任务"),
    ("resident", "有状态实体"),
    ("rpc", "类型化 RPC"),
];

struct LikeBoard {
    backend: Backend,
    page: PageKey,
    totals: BTreeMap<&'static str, u64>,
    liked: Vec<&'static str>,
    notice: Option<String>,
}

impl LikeBoard {
    fn new(backend: &Backend) -> Self {
        Self {
            page: backend.live.page(),
            backend: backend.clone(),
            totals: BTreeMap::new(),
            liked: Vec::new(),
            notice: None,
        }
    }

    async fn total(&self, feature: &'static str) -> LiveResult<u64> {
        let total = self
            .backend
            .app
            .call(|app| async move { app.resident::<Likes>(feature).call(Total).await })
            .await?;
        Ok(total)
    }
}

impl LiveComponent for LikeBoard {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        let Some(feature) = event
            .target
            .strip_prefix("like_")
            .and_then(|key| FEATURES.iter().find(|(name, _)| *name == key))
        else {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        };
        self.notice = None;
        if self.liked.contains(&feature.0) {
            return Ok(());
        }
        if let Err(refusal) = self.backend.live.likes.admit(self.page) {
            self.notice = Some(refusal.message());
            return Ok(());
        }
        let key = feature.0;
        let total = self
            .backend
            .app
            .call(|app| async move { app.resident::<Likes>(key).call(Like).await })
            .await?;
        self.liked.push(key);
        self.totals.insert(key, total);
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        let start = Instant::now() + Duration::from_secs(1);
        let beats = stream::unfold(
            interval_at(start, Duration::from_secs(3)),
            |mut clock| async move {
                clock.tick().await;
                Some((Ok(json!("refresh")), clock))
            },
        );
        vec![StreamSpec::new("likes_refresh", beats)]
    }

    async fn on_stream(&mut self, _item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        for (feature, _) in FEATURES {
            let total = self.total(feature).await?;
            self.totals.insert(feature, total);
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let rows = FEATURES.iter().map(|(feature, title)| {
            let total = self
                .totals
                .get(feature)
                .map_or_else(|| "--".to_owned(), u64::to_string);
            let done = self.liked.contains(feature);
            let button = Button::make(if done {
                "已标记有用"
            } else {
                "这个特性有用"
            })
            .action(format!("like_{feature}"))
            .size(Size::Sm)
            .outlined();
            let button = if done { button.disabled() } else { button };
            HtmlDiv::new()
                .class("site-like-card")
                .data("liked", if done { "true" } else { "false" })
                .child(
                    HtmlDiv::new()
                        .class("site-like-info")
                        .child(
                            HtmlSpan::new()
                                .class("site-like-title")
                                .child(Html::text(title))
                                .to_html(),
                        )
                        .child(
                            HtmlSpan::new()
                                .class("site-live-count")
                                .child(Html::text(&total))
                                .to_html(),
                        )
                        .to_html(),
                )
                .child(ctx.render(button))
                .to_html()
        });
        let grid = HtmlDiv::new()
            .class("site-like-grid")
            .children(rows)
            .to_html();
        let notice = self
            .notice
            .as_deref()
            .map(|text| ctx.render(Alert::warning(text)));
        Html::fragment([grid, notice.unwrap_or_default(), attach()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demos::harness::booted;
    use kxed::plugins::livecell::Viewer;

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn each_key_counts_on_its_own_and_every_like_is_kept() {
        let site = booted().await;
        let task = site.app.resident::<Likes>("task");
        assert_eq!(task.call(Like).await.expect("liked"), 1);
        assert_eq!(task.call(Like).await.expect("liked"), 2);
        assert_eq!(
            site.app
                .resident::<Likes>("event")
                .call(Total)
                .await
                .expect("read"),
            0
        );
        site.app.shutdown().await.expect("stops");
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn a_page_likes_a_feature_once_and_the_total_is_shared() {
        let site = booted().await;
        let mut first = site
            .runtime
            .test("/docs/guide/residents", Viewer::anonymous())
            .await
            .expect("mounts");
        first.call("like_cron", []).await.expect("liked");
        first
            .call("like_cron", [])
            .await
            .expect("ignored the second time");
        first.assert_see("已标记有用");
        assert_eq!(
            site.app
                .resident::<Likes>("cron")
                .call(Total)
                .await
                .expect("read"),
            1
        );
        let mut second = site
            .runtime
            .test("/docs/guide/residents", Viewer::anonymous())
            .await
            .expect("mounts");
        second.call("like_cron", []).await.expect("liked");
        assert_eq!(
            site.app
                .resident::<Likes>("cron")
                .call(Total)
                .await
                .expect("read"),
            2
        );
        site.app.shutdown().await.expect("stops");
    }
}
