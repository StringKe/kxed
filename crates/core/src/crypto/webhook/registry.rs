use super::WebhookSource;
use crate::AppCtx;
use std::any::type_name;
use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

/// 经 `App::webhook::<S>()` 登记、密钥进了预检的来源名，由 `start` 作为框架 state 注入。
#[derive(Clone, Debug, Default)]
pub struct WebhookSources(BTreeSet<&'static str>);

impl WebhookSources {
    pub fn new(names: impl IntoIterator<Item = &'static str>) -> Self {
        Self(names.into_iter().collect())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

static WARNED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

/// 没登记的来源照常可用，只是缺密钥要到这里才 500；每个来源每进程提示一次。没有这份 state（PluginHarness）时不判定。
pub(super) fn warn_unregistered<S: WebhookSource>(ctx: &AppCtx) {
    let Some(sources) = ctx.state::<WebhookSources>() else {
        return;
    };
    if sources.contains(S::NAME) {
        return;
    }
    let first = WARNED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(S::NAME);
    if first {
        tracing::warn!(
            target: "kxed::webhook",
            source = S::NAME,
            "webhook source {} is not registered, so config check and start do not verify webhooks.{}; add `.webhook::<{}>()` to App",
            type_name::<S>(),
            S::NAME,
            short_name::<S>()
        );
    }
}

fn short_name<S>() -> &'static str {
    let name = type_name::<S>();
    name.rsplit("::").next().unwrap_or(name)
}
