//! 一块卡片的一次取数，以及进入页面时逐卡在后台取数：期限、限流与结果交接。

use super::{ErasedWidget, Reading, WidgetData};
use crate::ResourceError;
use kxed_livecell_sdui::{MountCtx, TopicMessage, Viewer};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::{timeout_at, Instant};

/// 一块卡片一次取数的结局：`load` 的结果，或在期限内没有返回。
pub(super) enum Loaded {
    Done(Result<WidgetData<Reading>, ResourceError>),
    TimedOut,
}

/// 后台取数的结论放在这里，消息只带卡片序号：类型擦除后的读数不能序列化进 `TopicMessage`。
pub(super) type Arrivals = Arc<Mutex<HashMap<usize, Loaded>>>;

const LOAD_KEY: &str = "$dashboard.load.";

/// 期限从这块卡片真正开始取数时算起；整轮到期后才轮到的卡片不再调用 `load`。
pub(super) async fn fetch(
    widget: &dyn ErasedWidget,
    viewer: &Viewer,
    limit: Duration,
    round: Instant,
) -> Loaded {
    let started = Instant::now();
    if started >= round {
        return Loaded::TimedOut;
    }
    match timeout_at((started + limit).min(round), widget.load(viewer)).await {
        Ok(result) => Loaded::Done(result),
        Err(_) => Loaded::TimedOut,
    }
}

/// 每块卡片一个 `load_async`，共用一个按 `concurrency` 限流的名额池：先取完的卡片立即让出名额，
/// 卡住的卡片只占自己那一个；整轮到期时还在排队的卡片直接记为超时。
pub(super) fn schedule(
    ctx: &mut MountCtx<'_>,
    widgets: Vec<(usize, Arc<dyn ErasedWidget>)>,
    arrivals: &Arrivals,
    concurrency: usize,
    limit: Duration,
    round: Instant,
) {
    let gate = Arc::new(Semaphore::new(concurrency.max(1)));
    let viewer = ctx.viewer().clone();
    for (index, widget) in widgets {
        let gate = Arc::clone(&gate);
        let viewer = viewer.clone();
        let arrivals = Arc::clone(arrivals);
        ctx.load_async(format!("{LOAD_KEY}{index}"), async move {
            let loaded = match timeout_at(round, gate.acquire_owned()).await {
                Ok(Ok(_permit)) => fetch(&*widget, &viewer, limit, round).await,
                _ => Loaded::TimedOut,
            };
            arrivals
                .lock()
                .expect("Fly dashboard arrivals")
                .insert(index, loaded);
        });
    }
}

/// `schedule` 登记的那一块卡片的序号；别的消息不是卡片取数的结果。
pub(super) fn arrived(message: &TopicMessage) -> Option<usize> {
    if !message.topic.is_empty() {
        return None;
    }
    message.name.strip_prefix(LOAD_KEY)?.parse().ok()
}
