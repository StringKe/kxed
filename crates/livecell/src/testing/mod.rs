//! `LiveTest` 不经浏览器与 WebSocket 驱动一张页面：mount、写字段、调动作，断言渲染出的 HTML 与返回的 Effect，走浏览器同一条 wire 命令路径，revision、csrf 与事件 id 由驱动维护。
//! `testing` feature 的 `LiveBrowser` 用真实 Chrome 驱动已运行的应用。

use crate::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Effect, LivecellRuntime, Locale,
    MountError, MountedPage, PROTOCOL_VERSION, RuntimeError, ServerMessage, Viewer,
};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

mod assert;
#[cfg(feature = "testing")]
mod browser;
mod summary;
#[cfg(test)]
mod tests;
mod wire;

#[cfg(feature = "testing")]
pub use browser::LiveBrowser;

/// 一张已 mount 的页面。`set` 先攒字段更新，`call`、`submit`、`batch` 或 `sync` 时与浏览器一样整批发出。
pub struct LiveTest<'a> {
    runtime: &'a LivecellRuntime,
    viewer: Viewer,
    page: String,
    connection: String,
    csrf: String,
    session: String,
    guard: Option<String>,
    revision: u64,
    html: String,
    pending: Vec<ComponentUpdate>,
    last: Option<ServerMessage>,
    sent: Option<ClientMessage>,
    events: u64,
    restored: usize,
}

impl LivecellRuntime {
    /// 以 `viewer` 的身份 mount `path`（可带 `?query`），返回驱动它的 [`LiveTest`]；mount 被拒时返回 `MountError`。
    pub async fn test(&self, path: &str, viewer: Viewer) -> Result<LiveTest<'_>, MountError> {
        let (route, query) = split_query(path);
        let mounted = self.mount(route, query, viewer.clone()).await?;
        Ok(self.drive(mounted, viewer))
    }

    /// 与 [`LivecellRuntime::test`] 相同，页面按 `locale` 渲染，等同宿主协商出该语言。
    pub async fn test_localized(
        &self,
        path: &str,
        viewer: Viewer,
        locale: Locale,
    ) -> Result<LiveTest<'_>, MountError> {
        let (route, query) = split_query(path);
        let mounted = self
            .mount_localized(route, query, viewer.clone(), None, locale)
            .await?;
        Ok(self.drive(mounted, viewer))
    }

    fn drive(&self, mounted: MountedPage, viewer: Viewer) -> LiveTest<'_> {
        LiveTest {
            runtime: self,
            viewer,
            html: mounted.html,
            page: mounted.page,
            connection: mounted.connection,
            csrf: mounted.csrf,
            session: mounted.session,
            guard: mounted.guard,
            revision: mounted.revision,
            pending: Vec::new(),
            last: None,
            sent: None,
            events: 0,
            restored: 0,
        }
    }
}

fn split_query(path: &str) -> (&str, Option<&str>) {
    match path.split_once('?') {
        Some((route, query)) => (route, Some(query)),
        None => (path, None),
    }
}

impl LiveTest<'_> {
    /// 记下一条字段更新，例如 `set("field:title", "Lamp")`；下一次 `call`、`batch` 或 `sync` 时发出。
    pub fn set(&mut self, path: impl Into<String>, value: impl Serialize) -> &mut Self {
        let value = serde_json::to_value(value)
            .unwrap_or_else(|error| panic!("the livecell field value is not JSON: {error}"));
        self.pending.push(ComponentUpdate {
            path: path.into(),
            value,
            part: None,
        });
        self
    }

    /// 连同攒下的字段更新调用组件动作 `method`；业务错误在 `response().error` 里，协议与授权失败返回 `RuntimeError`。
    pub async fn call(
        &mut self,
        method: &str,
        params: impl IntoIterator<Item = Value>,
    ) -> Result<&ServerMessage, RuntimeError> {
        self.send(vec![self.component_call(method, params)]).await
    }

    /// 提交表单：与浏览器的 `data-livecell-submit` 一样，先发出 `set` 攒下的字段值，再不带参数调用动作 `method`。
    pub async fn submit(&mut self, method: &str) -> Result<&ServerMessage, RuntimeError> {
        self.call(method, []).await
    }

    /// 原样重发最近一条命令，事件 id 与 revision 都不变，模拟网络重传；服务端应按事件 id 回放回执而不重复执行。
    pub async fn resend(&mut self) -> Result<&ServerMessage, RuntimeError> {
        let message = self
            .sent
            .clone()
            .expect("resend needs a command that was sent before");
        self.deliver(message).await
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

    /// 页面当前的 HTML：mount 时的首屏，之后每条命令返回时取最近一次整页渲染的结果，包括期间由推送触发的渲染。断言画面用它，不要在 `effects()` 里找整页 `Morph`：画面没变时回执不带更新，变了通常只带局部补丁。
    pub fn html(&self) -> &str {
        &self.html
    }

    /// 最近一次命令的响应；还没发过命令时为 `None`。
    pub fn response(&self) -> Option<&ServerMessage> {
        self.last.as_ref()
    }

    /// 最近一次响应里的 Effect；还没发过命令时为空。
    pub fn effects(&self) -> &[Effect] {
        self.last
            .as_ref()
            .map_or(&[], |last| last.effects.as_slice())
    }

    /// 最近一次 `remount_on` 回放成功的表单条目数；没重挂过时为 0。
    pub fn restored(&self) -> usize {
        self.restored
    }

    pub(super) fn component_call(
        &self,
        method: &str,
        params: impl IntoIterator<Item = Value>,
    ) -> ComponentCall {
        ComponentCall {
            method: method.to_owned(),
            params: params.into_iter().collect(),
            metadata: Value::Object(serde_json::Map::new()),
        }
    }

    /// 组装一条指向本页的命令：凭据、revision 与事件 id 都由驱动提供。
    pub(super) fn message(
        &mut self,
        kind: ClientKind,
        target: String,
        updates: Vec<ComponentUpdate>,
        calls: Vec<ComponentCall>,
    ) -> ClientMessage {
        self.events += 1;
        ClientMessage {
            version: PROTOCOL_VERSION,
            connection: self.connection.clone(),
            page: self.page.clone(),
            guard: self.guard.clone(),
            csrf: self.csrf.clone(),
            revision: self.revision,
            event_id: format!("live-test-{}", self.events),
            kind,
            target,
            payload: Value::Object(serde_json::Map::new()),
            updates,
            calls,
            last_applied_seq: None,
        }
    }

    pub(super) async fn send(
        &mut self,
        calls: Vec<ComponentCall>,
    ) -> Result<&ServerMessage, RuntimeError> {
        let updates = std::mem::take(&mut self.pending);
        let message = self.message(ClientKind::Event, "$batch".to_owned(), updates, calls);
        self.sent = Some(message.clone());
        self.deliver(message).await
    }

    pub(super) async fn deliver(
        &mut self,
        message: ClientMessage,
    ) -> Result<&ServerMessage, RuntimeError> {
        // 驱动等同本版本的浏览器脚本，与它一样声明支持区域补丁；不声明会被当成旧脚本，站内跳转退成整页加载。
        // 命令的 future 很大，装箱后再套作用域，调试构建下测试线程的栈才放得下。
        let handled = Box::pin(self.runtime.handle(message, &self.viewer));
        let response = crate::with_region_patch_cap(true, handled).await?;
        // 回执可能只带局部补丁，画面没变时什么都不带；期间的推送也不经过这里。
        if let Some(latest) = self.runtime.page_last_html(&response.page).await {
            self.html = latest;
        }
        self.absorb(&response);
        Ok(self.last.insert(response))
    }

    /// 整页重渲染的 Morph 以页面 id 为目标；导航后响应换成目标页面，Morph 目标为导航前的页面 id。
    pub(super) fn absorb(&mut self, response: &ServerMessage) {
        for effect in &response.effects {
            if let Effect::Morph { target, html } = effect
                && (*target == self.page || *target == response.page)
            {
                self.html.clone_from(html);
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
