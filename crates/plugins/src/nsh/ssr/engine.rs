use super::{tree::Document, NshPage};
use nsh_core::platform::{Idiom, Locale, Os};
use nsh_core::{
    url_scheme, ApproxTextEngine, EventKind, EventPayload, MountBatch, PayloadValue, Points, Size,
    ROOT_ID,
};
use nsh_engine::{Bundle, EngineConfig, LocalEngine, MountSink};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

#[derive(Default)]
struct State {
    tree: Document,
    error: Option<String>,
    head: Value,
}

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<State>>);

impl MountSink for Sink {
    fn submit(&self, batch: MountBatch) {
        self.0.lock().unwrap().tree.apply(batch);
    }

    fn report_error(&self, message: &str) {
        self.0
            .lock()
            .unwrap()
            .error
            .get_or_insert_with(|| message.to_owned());
    }

    fn needs_tree_order(&self) -> bool {
        true
    }
}

pub(super) struct Output {
    pub body: String,
    pub head: Value,
}

pub(super) fn render(
    source: &str,
    page: &NshPage,
    url: &Url,
    base: &Url,
    budget: Duration,
    assets: &Value,
    capabilities: &str,
) -> Result<Output, String> {
    let started = Instant::now();
    let params = page
        .params
        .as_object()
        .ok_or("nsh 首屏数据必须是 JSON 对象")?;
    let bundle = Bundle::source(super::random::with_crypto(source)?)
        .with_base_url(base.as_str().to_owned())
        .with_capabilities_json(Some(capabilities))?;
    let mut config = EngineConfig::new(bundle);
    config.ui_sets = vec![nsh_base::registry()];
    let (width, height) = page.viewport;
    config.viewport = Size::new(Points(f32::from(width)), Points(f32::from(height)));
    config.header_heights = nsh_core::NO_NATIVE_HEADER;
    config.environment.os = Os::Web;
    config.environment.idiom = if width >= 1024 {
        Idiom::Desktop
    } else if width >= 768 {
        Idiom::Pad
    } else {
        Idiom::Phone
    };
    config.environment.locale = Locale::parse(&page.lang).ok_or("nsh 页面语言无效")?;
    config.limits.load_budget = budget;
    config.limits.call_budget = budget.min(Duration::from_millis(250));
    config.limits.stack_bytes = 512 * 1024;
    config.limits.memory_bytes = 64 << 20;
    config.limits.max_nodes = 20_000;
    config.host.set_params(params.clone());
    let sink = Sink::default();
    let state = sink.0.clone();
    config.host.handle("kx:head", move |call| {
        state.lock().unwrap().head = call.data().clone();
    });
    let payload = EventPayload::Map(vec![
        (url_scheme::URL, PayloadValue::Str(url.to_string())),
        (url_scheme::PAGE, PayloadValue::Bool(true)),
        (url_scheme::QUIET, PayloadValue::Bool(true)),
        (url_scheme::BASE, PayloadValue::Str(base.to_string())),
    ]);
    let app = LocalEngine::start_with(config, ApproxTextEngine, sink.clone(), |control| {
        control.dispatch_event(ROOT_ID, EventKind::UrlScheme, payload);
    });
    let Some(mut app) = app else {
        return Err(sink
            .0
            .lock()
            .unwrap()
            .error
            .take()
            .unwrap_or_else(|| "nsh 启动失败".into()));
    };
    // 只排空已就绪的事件。首屏的异步读取由请求加载器完成，不能等待轮询和动画停止。
    for _ in 0..8 {
        if started.elapsed() >= budget {
            return Err("nsh 渲染超时".into());
        }
        let next = app.pump();
        if next.is_none_or(|at| at > Instant::now()) {
            break;
        }
    }
    let mut state = sink.0.lock().unwrap();
    if let Some(error) = state.error.take() {
        return Err(error);
    }
    Ok(Output {
        body: state.tree.render(assets)?,
        head: std::mem::take(&mut state.head),
    })
}
