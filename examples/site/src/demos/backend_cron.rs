//! Cron：站点自己的计划每分钟触发一次 Task，页面显示上次触发的时间、累计次数与下次触发的倒计时。
//! 服务端只在触发时推送一次，倒计时与「上次触发在几秒前」由浏览器按推送里的时间自己数。

use super::Demo;
use crate::live::{attach, Backend, Beat, Live};
use futures_util::stream;
use kxed::plugins::livecell::elements::{HtmlCode, HtmlDiv, HtmlP, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::prelude::*;
use kxed::serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

const FILE: &str = include_str!("backend_cron.rs");

pub const DEMOS: &[Demo] = &[Demo::backend("cron/heartbeat", FILE, |backend| {
    ComponentBox::new(Watch::new(backend))
})];

// demo: cron/heartbeat
/// 六段表达式，第一段是秒：每分钟的第 0 秒触发，`demos::backend` 里 `App::new().cron(SCHEDULE, Heartbeat)`。
pub const SCHEDULE: &str = "0 * * * * *";

#[derive(Serialize, Deserialize)]
pub struct Heartbeat;

#[task]
impl NormalTask for Heartbeat {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        ctx.require_state::<Live>()?.pulse.fire(SystemTime::now());
        Ok(())
    }
}
// end

struct Watch {
    backend: Backend,
    /// 第一次推送之前没有数据：可缓存的首屏不能带随时间变化的内容。
    seen: Option<(Beat, SystemTime)>,
}

impl Watch {
    fn new(backend: &Backend) -> Self {
        Self {
            backend: backend.clone(),
            seen: None,
        }
    }
}

/// 触发时发给浏览器的一份快照：倒计时不轮询，浏览器按推送里的时间自己数。
#[derive(Debug, Serialize)]
struct Tick {
    count: u64,
    /// 上次触发到这次推送之间的秒数。
    fired: Option<u64>,
    /// 计划距离下一次触发的秒数。
    next: u64,
}

impl LiveComponent for Watch {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn streams(&self) -> Vec<StreamSpec> {
        let fired = self.backend.live.pulse.fired();
        // 订阅时立刻推一次，打开页面或回到前台就有快照；之后只在计划真正触发时推。
        let beats = stream::unfold((fired, true), |(mut fired, first)| async move {
            if !first && fired.changed().await.is_err() {
                return None;
            }
            let count = *fired.borrow_and_update();
            Some((Ok(json!(count)), (fired, false)))
        });
        vec![StreamSpec::new("heartbeat_fired", beats)]
    }

    async fn on_stream(&mut self, _item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.seen = Some((self.backend.live.pulse.beat(), SystemTime::now()));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        let head = HtmlDiv::new()
            .class("site-cron-head")
            .child(
                HtmlSpan::new()
                    .class("site-cron-status")
                    .child(
                        HtmlSpan::new()
                            .class("site-demo-dot")
                            .aria("hidden", "true")
                            .to_html(),
                    )
                    .child(Html::text("每分钟整点触发"))
                    .to_html(),
            )
            .child(
                HtmlCode::new()
                    .class("site-live-badge")
                    .child(Html::text(SCHEDULE))
                    .to_html(),
            )
            .to_html();
        let bar = HtmlDiv::new()
            .class("site-cron-track")
            .aria("hidden", "true")
            .child(HtmlSpan::new().class("site-cron-fill").to_html())
            .to_html();
        let note = match self.seen {
            None => HtmlP::new()
                .class("site-live-note")
                .child(Html::text("正在读取计划的触发记录..."))
                .to_html(),
            Some((beat, now)) => {
                let tick = tick(beat, now);
                HtmlP::new()
                    .class("site-live-note")
                    .data("site-clock", json!(&tick).to_string())
                    .child(Html::text(&clock_text(&tick)))
                    .to_html()
            }
        };
        let box_el = HtmlDiv::new()
            .class("site-cron-box")
            .child(head)
            .child(bar)
            .child(note)
            .to_html();
        Html::fragment([box_el, attach()])
    }
}

/// 页面上的三句话：上次触发距今、累计次数、下次触发的倒计时；`fired` 与 `next` 都由浏览器加上流逝的时间。
fn tick(beat: Beat, now: SystemTime) -> Tick {
    Tick {
        count: beat.count,
        fired: beat
            .last
            .and_then(|at| now.duration_since(at).ok())
            .map(|ago| ago.as_secs()),
        next: next_in(now),
    }
}

fn next_in(now: SystemTime) -> u64 {
    let since_epoch = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    60 - since_epoch % 60
}

fn clock_text(tick: &Tick) -> String {
    let last = match tick.fired {
        Some(ago) => format!("上次触发在 {ago} 秒前"),
        None => "进程启动后还没触发过".to_owned(),
    };
    format!(
        "{last}，累计触发 {} 次，{} 秒后再次触发。",
        tick.count, tick.next
    )
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_snapshot_counts_down_to_the_next_minute_and_reports_the_last_firing() {
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        let fresh = tick(Beat::default(), at(1_000_000_010));
        assert_eq!((fresh.count, fresh.fired, fresh.next), (0, None, 10));
        assert!(clock_text(&fresh).contains("还没触发过"), "{fresh:?}");
        let fired = tick(
            Beat {
                count: 3,
                last: Some(at(1_000_000_020)),
            },
            at(1_000_000_035),
        );
        assert_eq!((fired.fired, fired.next), (Some(15), 45));
        let text = clock_text(&fired);
        assert!(
            text.contains("15 秒前") && text.contains("累计触发 3 次") && text.contains("45 秒后"),
            "{text}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demos::harness::booted;
    use kxed::task::CronSchedule;

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn each_run_of_the_task_is_counted_and_the_schedule_is_every_minute() {
        let site = booted().await;
        assert!(CronSchedule::parse(SCHEDULE).is_ok());
        site.app
            .submit(Heartbeat)
            .await
            .expect("submitted")
            .output()
            .await
            .expect("ran");
        site.app
            .submit(Heartbeat)
            .await
            .expect("submitted")
            .output()
            .await
            .expect("ran");
        let beat = site.live.pulse.beat();
        assert_eq!(beat.count, 2);
        assert!(beat.last.is_some());
        site.app.shutdown().await.expect("stops");
    }
}
