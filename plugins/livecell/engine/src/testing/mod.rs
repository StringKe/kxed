//! `LiveTest` 不经浏览器与 WebSocket 驱动一张页面：mount、写字段、调动作，断言渲染出的 HTML 与返回的 Effect，
//! 走浏览器同一条 wire 命令路径，revision、csrf 与事件 id 由驱动维护。`testing` feature 的 `LiveBrowser` 用真实 Chrome 驱动已运行的应用。

use crate::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Dispatch, Effect, LivecellRuntime,
    MountError, RuntimeError, ServerMessage, Viewer, PROTOCOL_VERSION,
};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

#[cfg(feature = "testing")]
mod browser;
#[cfg(test)]
mod tests;

#[cfg(feature = "testing")]
pub use browser::LiveBrowser;

/// 一张已 mount 的页面。`set` 先攒字段更新，`call` 或 `sync` 时与浏览器一样整批发出。
pub struct LiveTest<'a> {
    runtime: &'a LivecellRuntime,
    viewer: Viewer,
    page: String,
    connection: String,
    csrf: String,
    guard: Option<String>,
    revision: u64,
    html: String,
    pending: Vec<ComponentUpdate>,
    last: Option<ServerMessage>,
    events: u64,
}

impl LivecellRuntime {
    /// 以 `viewer` 的身份 mount `path`（可带 `?query`），返回驱动它的 [`LiveTest`]；mount 被拒时返回 `MountError`。
    pub async fn test(&self, path: &str, viewer: Viewer) -> Result<LiveTest<'_>, MountError> {
        let (route, query) = match path.split_once('?') {
            Some((route, query)) => (route, Some(query)),
            None => (path, None),
        };
        let mounted = self.mount(route, query, viewer.clone()).await?;
        Ok(LiveTest {
            runtime: self,
            viewer,
            html: mounted.html.__rendered().to_owned(),
            page: mounted.page,
            connection: mounted.connection,
            csrf: mounted.csrf,
            guard: mounted.guard,
            revision: mounted.revision,
            pending: Vec::new(),
            last: None,
            events: 0,
        })
    }
}

impl LiveTest<'_> {
    /// 记下一条字段更新，例如 `set("field:title", "Lamp")`；下一次 `call` 或 `sync` 时发出。
    pub fn set(&mut self, path: impl Into<String>, value: impl Serialize) -> &mut Self {
        let value = serde_json::to_value(value)
            .unwrap_or_else(|error| panic!("the livecell field value is not JSON: {error}"));
        self.pending.push(ComponentUpdate {
            path: path.into(),
            value,
        });
        self
    }

    /// 连同攒下的字段更新调用组件动作 `method`；业务错误在 `response().error` 里，协议与授权失败返回 `RuntimeError`。
    pub async fn call(
        &mut self,
        method: &str,
        params: impl IntoIterator<Item = Value>,
    ) -> Result<&ServerMessage, RuntimeError> {
        let call = ComponentCall {
            method: method.to_owned(),
            params: params.into_iter().collect(),
            metadata: Value::Object(serde_json::Map::new()),
        };
        self.send(vec![call]).await
    }

    /// 只发出攒下的字段更新，不调用动作。
    pub async fn sync(&mut self) -> Result<&ServerMessage, RuntimeError> {
        self.send(Vec::new()).await
    }

    /// 等本页 `mount` 里登记的全部 `load_async` 结果交给 `info`，再把整页按当前状态渲染进 `html()`；`limit` 内没完成或页面已摘除时 panic。
    pub async fn wait_loaded(&mut self, limit: Duration) -> &mut Self {
        match tokio::time::timeout(limit, self.runtime.loaded_html(&self.page)).await {
            Ok(Ok(html)) => self.html = html,
            Ok(Err(error)) => panic!("the page could not finish its async loads: {error}"),
            Err(_) => panic!(
                "the page did not finish its async loads within {limit:?}; the HTML was: {}",
                self.html
            ),
        }
        self
    }

    /// 页面当前的 HTML：mount 时的首屏，之后是最近一次整页重渲染的结果。
    pub fn html(&self) -> &str {
        &self.html
    }

    /// 最近一次 `call` 或 `sync` 的响应。
    pub fn response(&self) -> Option<&ServerMessage> {
        self.last.as_ref()
    }

    /// 最近一次响应里的 Effect；还没发过命令时为空。
    pub fn effects(&self) -> &[Effect] {
        self.last
            .as_ref()
            .map_or(&[], |last| last.effects.as_slice())
    }

    #[track_caller]
    pub fn assert_see(&self, text: &str) -> &Self {
        if !self.html.contains(text) {
            panic!(
                "expected the page to contain {text:?}; the HTML was: {}",
                self.html
            );
        }
        self
    }

    #[track_caller]
    pub fn assert_dont_see(&self, text: &str) -> &Self {
        if self.html.contains(text) {
            panic!(
                "expected the page not to contain {text:?}; the HTML was: {}",
                self.html
            );
        }
        self
    }

    /// 最近一次响应要求浏览器整页跳到 `url`。
    #[track_caller]
    pub fn assert_redirect(&self, url: &str) -> &Self {
        let found = self
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Redirect { url: target } if target == url));
        if !found {
            panic!(
                "expected a redirect to {url}; the effects were {:?}",
                self.effects()
            );
        }
        self
    }

    /// 最近一次响应带校验错误。
    #[track_caller]
    pub fn assert_has_errors(&self) -> &Self {
        if !self
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Validation { .. }))
        {
            panic!(
                "expected validation errors; the effects were {:?}",
                self.effects()
            );
        }
        self
    }

    /// 最近一次响应既没有校验错误也没有命令错误。
    #[track_caller]
    pub fn assert_no_errors(&self) -> &Self {
        let error = self.last.as_ref().and_then(|last| last.error.as_ref());
        let invalid = self
            .effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Validation { .. }));
        if error.is_some() || invalid {
            panic!(
                "expected no errors; the error was {error:?} and the effects were {:?}",
                self.effects()
            );
        }
        self
    }

    /// 最近一次响应向浏览器派发了名为 `name` 的事件。
    #[track_caller]
    pub fn assert_dispatched(&self, name: &str) -> &Self {
        let dispatches: &[Dispatch] = self
            .last
            .as_ref()
            .map_or(&[], |last| last.dispatches.as_slice());
        if !dispatches.iter().any(|dispatch| dispatch.name == name) {
            panic!("expected a dispatch named {name}; found {dispatches:?}");
        }
        self
    }

    async fn send(&mut self, calls: Vec<ComponentCall>) -> Result<&ServerMessage, RuntimeError> {
        self.events += 1;
        let message = ClientMessage {
            version: PROTOCOL_VERSION,
            connection: self.connection.clone(),
            page: self.page.clone(),
            guard: self.guard.clone(),
            csrf: self.csrf.clone(),
            revision: self.revision,
            event_id: format!("live-test-{}", self.events),
            kind: ClientKind::Event,
            target: "$batch".to_owned(),
            payload: Value::Object(serde_json::Map::new()),
            updates: std::mem::take(&mut self.pending),
            calls,
        };
        let response = self.runtime.handle(message, &self.viewer).await?;
        self.absorb(&response);
        Ok(self.last.insert(response))
    }

    /// 整页重渲染的 Morph 以页面 id 为目标；导航后响应换成新页面，目标是旧页面 id。
    fn absorb(&mut self, response: &ServerMessage) {
        for effect in &response.effects {
            if let Effect::Morph { target, html } = effect {
                if *target == self.page || *target == response.page {
                    self.html.clone_from(html);
                }
            }
        }
        self.page.clone_from(&response.page);
        self.revision = response.revision;
        if let Some(connection) = &response.connection {
            self.connection.clone_from(connection);
        }
        if let Some(csrf) = &response.csrf {
            self.csrf.clone_from(csrf);
        }
    }
}
