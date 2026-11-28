//! Task：对已发布文档按大区分步统计字数，页面实时显示排队、执行、进度、完成或失败，失败的任务按重试策略再执行一次。

use super::Demo;
use crate::live::{attach, Backend, Live, PageKey, Steps, RUN_TTL};
use futures_util::stream;
use kxed::plugins::livecell::elements::{HtmlDiv, HtmlP, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::task::{RetryPolicy, TaskHandle, TaskStatus};
use kxed::tokio::time::{interval_at, sleep, Instant as Tick};
use std::time::{Duration, Instant};

const FILE: &str = include_str!("backend_task.rs");

pub const DEMOS: &[Demo] = &[Demo::backend("task/doc-stats", FILE, |backend| {
    ComponentBox::new(DocStats::new(backend))
})];

// demo: task/doc-stats
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    Normal,
    /// 第一次执行在第三步失败，重试后成功。
    FailOnce,
    /// 每次执行都在第三步失败，重试用尽后任务失败。
    FailAlways,
}

#[derive(Serialize, Deserialize)]
struct CountDocs {
    mode: Mode,
}

#[derive(Clone, Serialize, Deserialize)]
struct Counted {
    docs: usize,
    chars: usize,
}

#[task]
impl NormalTask for CountDocs {
    async fn run(self, ctx: &TaskCtx) -> Result<Counted, AppErr> {
        let live = ctx.require_state::<Live>()?;
        let sections = live.library.sections();
        let total = sections.len() as u32;
        let mut counted = Counted { docs: 0, chars: 0 };
        // `attempt()` 从 0 计，页面上写「第几次执行」所以加 1。
        let attempt = ctx.attempt() + 1;
        for (index, section) in sections.iter().enumerate() {
            let done = index as u32;
            let progress = Steps {
                done,
                total,
                attempt,
            };
            live.board.step(ctx.id(), progress, Instant::now());
            let broken = match self.mode {
                Mode::Normal => false,
                Mode::FailOnce => attempt == 1,
                Mode::FailAlways => true,
            };
            if broken && done == 2 {
                // 503 是确定没执行的失败，重试策略会再来一次。
                return Err(AppErr::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "worker restarted",
                ));
            }
            let (docs, chars) = live.library.counts(section);
            counted.docs += docs;
            counted.chars += chars;
            sleep(live.step).await;
        }
        live.board.step(
            ctx.id(),
            Steps {
                done: total,
                total,
                attempt,
            },
            Instant::now(),
        );
        live.board.finish(ctx.id());
        Ok(counted)
    }
}
// end

struct Tracked {
    mode: Mode,
    handle: TaskHandle<CountDocs>,
    status: TaskStatus,
    outcome: Option<Result<Counted, String>>,
}

struct DocStats {
    backend: Backend,
    page: PageKey,
    runs: Vec<Tracked>,
    notice: Option<String>,
}

impl DocStats {
    fn new(backend: &Backend) -> Self {
        Self {
            page: backend.live.page(),
            backend: backend.clone(),
            runs: Vec::new(),
            notice: None,
        }
    }

    async fn submit(&mut self, mode: Mode) -> LiveResult {
        let live = self.backend.live.clone();
        self.notice = None;
        // 先原子地占一个全站名额（还没开始执行的也算），两个页面同时提交不会一起越过上限；被拒绝或提交失败时还回去。
        if !live.board.reserve(Instant::now()) {
            self.notice = Some("全站排队的演示任务已满，请稍后再试。".to_owned());
            return Ok(());
        }
        if let Err(refusal) = live.tasks.admit(self.page) {
            live.board.release();
            self.notice = Some(refusal.message());
            return Ok(());
        }
        let submitted = self
            .backend
            .app
            .call(|app| async move {
                app.submit(CountDocs { mode })
                    .retry(RetryPolicy::fixed(2, Duration::from_secs(1)))
                    .timeout(RUN_TTL)
                    .await
            })
            .await;
        let handle = match submitted {
            Ok(handle) => handle,
            Err(error) => {
                live.board.release();
                return Err(error.into());
            }
        };
        self.runs.insert(
            0,
            Tracked {
                mode,
                handle,
                status: TaskStatus::Queued,
                outcome: None,
            },
        );
        self.runs.truncate(3);
        Ok(())
    }
}

impl LiveComponent for DocStats {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "stats_run" => self.submit(Mode::Normal).await,
            "stats_run_fail_once" => self.submit(Mode::FailOnce).await,
            "stats_run_fail_always" => self.submit(Mode::FailAlways).await,
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn streams(&self) -> Vec<StreamSpec> {
        if self
            .runs
            .iter()
            .all(|run| run.status.is_terminal() && run.outcome.is_some())
        {
            return Vec::new();
        }
        let start = Tick::now() + Duration::from_millis(500);
        let beats = stream::unfold(
            interval_at(start, Duration::from_millis(500)),
            |mut clock| async move {
                clock.tick().await;
                Some((Ok(json!("poll")), clock))
            },
        );
        vec![StreamSpec::new("stats_poll", beats)]
    }

    async fn on_stream(&mut self, _item: StreamItem, _ctx: &mut EventCtx<'_>) -> LiveResult {
        for run in &mut self.runs {
            if let Ok(status) = run.handle.status().await {
                run.status = status;
            }
            if run.status.is_terminal() && run.outcome.is_none() {
                let outcome = run.handle.output().await;
                run.outcome = Some(outcome.map_err(|error| error.to_string()));
            }
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let outlined = |label, action| ctx.render(Button::make(label).action(action).outlined());
        let buttons = HtmlDiv::new()
            .class("site-live-actions")
            .child(ctx.render(Button::make("统计全部文档").action("stats_run").primary()))
            .child(outlined("首次失败自动重试", "stats_run_fail_once"))
            .child(outlined("每次都失败", "stats_run_fail_always"))
            .to_html();
        let notice = self
            .notice
            .as_deref()
            .map(|t| ctx.render(Alert::warning(t)))
            .unwrap_or_default();
        let body = if self.runs.is_empty() {
            let hint = "点击上方按钮提交真实后台 Task，实时观察入队、分步进度与失败自动重试。";
            HtmlP::new()
                .class("site-live-empty")
                .child(Html::text(hint))
                .to_html()
        } else {
            let rows = self
                .runs
                .iter()
                .map(|run| run_row(&ctx, run, self.backend.live.board.progress(run.handle.id())));
            HtmlDiv::new()
                .class("site-live-list")
                .children(rows)
                .to_html()
        };
        Html::fragment([buttons, notice, body, attach()])
    }
}

fn run_row(ctx: &RenderCtx<'_>, run: &Tracked, progress: Option<Steps>) -> Html {
    let (label, color) = match run.status {
        TaskStatus::Scheduled | TaskStatus::Queued => ("排队中", Color::Warning),
        TaskStatus::Succeeded => ("完成", Color::Success),
        TaskStatus::Failed | TaskStatus::Dead => ("失败", Color::Danger),
        status if status.is_terminal() => ("已结束", Color::Danger),
        _ => ("执行中", Color::Primary),
    };
    let p = progress.unwrap_or_default();
    let percent = if p.total == 0 {
        0.0
    } else {
        f64::from(p.done) / f64::from(p.total) * 100.0
    };
    let mode = match run.mode {
        Mode::Normal => "正常模式",
        Mode::FailOnce => "首次失败重试",
        Mode::FailAlways => "持续失败",
    };
    let meta = match p.attempt {
        0 => mode.to_owned(),
        1 => format!("{mode} · 第 1 次执行"),
        n => format!("{mode} · 第 {n} 次执行（失败后自动重试）"),
    };
    let result = match &run.outcome {
        Some(Ok(counted)) => format!("共 {} 篇文档，{} 字", counted.docs, counted.chars),
        Some(Err(error)) => format!("失败：{error}"),
        None => format!("已完成 {} / {} 步", p.done, p.total),
    };
    HtmlDiv::new()
        .class("site-live-item site-live-row")
        .child(ctx.render(Badge::make(label).color(color)))
        .child(
            HtmlSpan::new()
                .class("site-live-meta")
                .child(Html::text(&meta))
                .to_html(),
        )
        .child(ctx.render(Progress::make(percent)))
        .child(
            HtmlP::new()
                .class("site-live-note")
                .child(Html::text(&result))
                .to_html(),
        )
        .to_html()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demos::harness::booted;
    use kxed::plugins::livecell::Viewer;

    async fn finished(mode: Mode) -> (Result<Counted, String>, Steps) {
        let site = booted().await;
        let handle = site
            .app
            .submit(CountDocs { mode })
            .retry(RetryPolicy::fixed(2, Duration::from_millis(20)))
            .await
            .expect("submitted");
        let outcome = handle.output().await.map_err(|error| error.to_string());
        let steps = site.live.board.progress(handle.id()).expect("reported");
        site.app.shutdown().await.expect("stops");
        (outcome, steps)
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn a_normal_run_counts_every_section_in_one_attempt() {
        let (outcome, steps) = finished(Mode::Normal).await;
        let counted = outcome.expect("counted");
        assert!(counted.docs >= 25 && counted.chars > 0);
        assert_eq!((steps.done, steps.attempt), (steps.total, 1));
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn a_failed_first_attempt_is_retried_and_the_second_succeeds() {
        let (outcome, steps) = finished(Mode::FailOnce).await;
        assert!(outcome.is_ok());
        assert_eq!(steps.attempt, 2);
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn a_run_that_always_fails_ends_failed_after_the_retries() {
        let (outcome, steps) = finished(Mode::FailAlways).await;
        assert!(outcome.is_err());
        assert_eq!((steps.attempt, steps.done), (2, 2));
    }

    #[kxed::tokio::test(flavor = "multi_thread")]
    async fn the_page_shows_a_submitted_run_and_refuses_the_fourth_in_a_minute() {
        let site = booted().await;
        let mut page = site
            .runtime
            .test("/docs/guide/tasks", Viewer::anonymous())
            .await
            .expect("mounts");
        page.assert_dont_see("排队中");
        page.call("stats_run", []).await.expect("submitted");
        page.assert_see("排队中");
        page.call("stats_run", []).await.expect("submitted");
        page.call("stats_run", []).await.expect("submitted");
        page.assert_dont_see("这个页面提交得太频繁");
        page.call("stats_run", []).await.expect("handled");
        page.assert_see("这个页面提交得太频繁");
        site.app.shutdown().await.expect("stops");
    }
}
