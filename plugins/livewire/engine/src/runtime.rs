use crate::address::PageAddressing;
use crate::{
    ClientKind, LiveComponent, MountContext, MountReason, NotificationRenderer, RenderContext,
    RenderOperation, ServerMessage, Viewer,
};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

#[cfg(test)]
use crate::{ClientMessage, ComponentEvent, Effect, EventContext, Html, PROTOCOL_VERSION};

mod authorize;
mod budget;
mod configuration;
mod delivery;
mod dispatch;
mod event;
mod expiry;
mod lease;
mod lifecycle;
mod model;
mod navigation;
mod notification;
mod outbound;
#[cfg(test)]
mod outbound_tests;
mod page_render;
mod push_response;
mod query;
mod realtime;
mod relay;
mod remount;
mod retired;
mod routes;
mod session;
mod upload;
pub use authorize::{
    NavigationAuthorizeRequest, NavigationAuthorizer, NavigationDecision, NavigationDecisionFuture,
};
pub use delivery::EffectDelivery;
use model::navigation_target;
pub(crate) use model::opaque_token;
pub use model::{LivewireLimits, MountError, MountedPage, RuntimeError};
use page_render::{render_page, HostLimits, Snapshot};
pub use relay::{ClusterRelay, RelayFrame, RelayTarget};
pub use remount::Remounted;
use routes::RouteRegistry;
use session::SessionState;
pub use session::{ConnectOutcome, ConnectedPage, SessionPush};
pub use upload::UploadCredentials;

type ComponentFactory = Arc<dyn Fn() -> Box<dyn LiveComponent> + Send + Sync>;

#[derive(Clone)]
pub struct LivewireRuntime {
    inner: Arc<RuntimeInner>,
}

struct RuntimeInner {
    config: LivewireLimits,
    /// 宿主在 start 期才拿得到的两个限额（recovery.max_store_bytes 与
    /// forward.max_pending_uploads）：构造期的 LivewireLimits 承载不了它们。
    host_limits: Mutex<HostLimits>,
    accepting: AtomicBool,
    /// recovery 开关：关闭时不渲染 store 块与 restore 标记，死 page 保持 404，N=1 的 HTML 与响应逐字节同开关开启前。
    recovery: AtomicBool,
    /// page 与 session token 的归址策略；默认 LocalAddressing，宿主在集群转发开启时注入。
    addressing: Mutex<Arc<dyn PageAddressing>>,
    /// 宿主集群扇出回调；未注入时 push/realtime/broadcast 只做本地投递。
    cluster_relay: Mutex<Option<relay::ClusterRelay>>,
    /// 宿主注入的目标路径裁决；未注入时 navigate 与 remount 的目标不再复核，
    /// 与不装 authz 的单机部署行为一致。
    navigation_authorizer: Mutex<Option<Arc<dyn authorize::NavigationAuthorizer>>>,
    /// build 期预热集合；None 表示未预热，渲染期 file 资产不做 Inline 降级，行为与今天一致。
    prewarmed_assets: Mutex<Option<Arc<HashSet<String>>>>,
    routes: Mutex<RouteRegistry>,
    pages: Mutex<HashMap<String, Arc<AsyncMutex<PageState>>>>,
    sessions: Mutex<HashMap<String, SessionState>>,
    pending_uploads: Mutex<upload::PendingUploads>,
    notification_renderer: Mutex<NotificationRenderer>,
    topic_authorizer: Mutex<crate::TopicAuthorizer>,
    upload_handler: Mutex<Option<crate::UploadHandler>>,
    assets: Mutex<crate::Assets>,
    retired: Mutex<VecDeque<retired::RetiredEvent>>,
    /// 重挂产物的回放环：浏览器超时后会以同一 event_id 重放同一条 POST，
    /// 不回放就每次净多建一个 page 并占住 max_pages_per_session。
    remounts: Mutex<VecDeque<remount::RemountEcho>>,
}

impl RuntimeInner {
    pub(super) fn recovery_enabled(&self) -> bool {
        self.recovery.load(Ordering::Acquire)
    }
}

struct PageState {
    connection: String,
    csrf: String,
    revision: u64,
    viewer: Viewer,
    session: String,
    topics: Vec<String>,
    component: Box<dyn LiveComponent>,
    field_store: serde_json::Value,
    /// 跨渲染累积的敏感字段路径：只用本次渲染收集到的标记，未渲染分支的明文会回到快照里。
    sensitive: BTreeSet<String>,
    processed: VecDeque<ProcessedOutcome>,
}

struct ProcessedOutcome {
    event_id: String,
    revision: u64,
    kind: ClientKind,
    target: String,
    payload: serde_json::Value,
    updates: Vec<crate::ComponentUpdate>,
    calls: Vec<crate::ComponentCall>,
    outcome: ServerMessage,
}

impl LivewireRuntime {
    pub async fn mount(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
    ) -> Result<MountedPage, MountError> {
        self.mount_internal(path, query, viewer, None, None, MountReason::Initial)
            .await
    }

    pub async fn mount_in_session(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
    ) -> Result<MountedPage, MountError> {
        self.mount_internal(path, query, viewer, session, None, MountReason::Initial)
            .await
    }

    async fn mount_internal(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
        replacing_page: Option<&str>,
        reason: MountReason,
    ) -> Result<MountedPage, MountError> {
        if !self.inner.accepting.load(Ordering::Acquire) {
            return Err(MountError::Draining);
        }
        self.sweep_expired().await;
        let matched = self
            .inner
            .routes
            .lock()
            .expect("Livewire route registry")
            .resolve(path)
            .ok_or(MountError::NotFound)?;
        let page = self.inner.mint_page_token()?;
        let connection = opaque_token().map_err(|_| MountError::Entropy)?;
        let csrf = opaque_token().map_err(|_| MountError::Entropy)?;
        let mut component = (matched.factory)();
        let mut context = MountContext::new(
            path,
            matched.pattern,
            matched.params,
            query,
            &viewer,
            reason,
        );
        component
            .mount(&mut context)
            .await
            .map_err(MountError::Component)?;
        let topics = context.into_topics();
        if topics.len() > self.inner.config.max_topics_per_page {
            let _ = component.drop_component().await;
            return Err(MountError::TooManyTopics);
        }
        let authorizer = self
            .inner
            .topic_authorizer
            .lock()
            .expect("Livewire topic authorizer")
            .clone();
        if topics
            .iter()
            .any(|topic| !authorizer.authorize(&viewer, topic))
        {
            let _ = component.drop_component().await;
            return Err(MountError::PrivateTopicUnauthorized);
        }
        let mut sensitive = BTreeSet::new();
        let html = render_page(
            component.as_ref(),
            RenderContext::new(&page, 0),
            &viewer,
            RenderOperation::Mount,
            &serde_json::Value::Object(Default::default()),
            Snapshot {
                restore: self.inner.recovery_enabled(),
                max_store_bytes: self.inner.max_store_bytes(),
                known_sensitive: &mut sensitive,
            },
        );
        let chrome = crate::PageChrome::capture(component.as_ref());
        let mut assets = crate::Assets::default()
            .styles(component.styles())
            .scripts(component.scripts());
        assets.extend(html.assets());
        // 预热集合外的渲染期 file 资产在其他节点注册表里不存在，响应改带 Inline 内容，
        // 使资产引用与 mount 顺序无关；注册表仍登记原始 File 源供本机 GET 服务。
        let prewarmed = self.inner.prewarmed_keys();
        let downgraded = prewarmed.as_ref().map(|keys| {
            let mut response_assets = assets.clone();
            response_assets.downgrade_unprewarmed(keys);
            response_assets
        });
        let descriptors = downgraded.as_ref().unwrap_or(&assets).descriptors();
        if let Err(error) = self
            .inner
            .check_html(html.as_str())
            .and_then(|()| self.inner.check_assets(&descriptors))
        {
            let _ = component.drop_component().await;
            return Err(budget::mount_limit(error));
        }
        {
            let mut registry = self.inner.assets.lock().expect("Livewire asset registry");
            registry.extend(&assets);
        }
        let mut state = Some(PageState {
            connection: connection.clone(),
            csrf: csrf.clone(),
            revision: 0,
            viewer: viewer.clone(),
            session: String::new(),
            topics: topics.clone(),
            component,
            field_store: serde_json::Value::Object(Default::default()),
            sensitive,
            processed: VecDeque::new(),
        });
        let registration = {
            let mut pages = self.inner.pages.lock().expect("Livewire pages");
            if !self.inner.accepting.load(Ordering::Acquire) {
                Err(MountError::Draining)
            } else if pages.len() >= self.inner.config.max_pages
                && !replacing_page.is_some_and(|old| pages.contains_key(old))
            {
                Err(MountError::Capacity)
            } else if pages.contains_key(&page) {
                Err(MountError::TokenCollision)
            } else {
                match self
                    .inner
                    .register_page(session, &page, &viewer, replacing_page)
                {
                    Ok(session) => {
                        let mut page_state = state.take().expect("unregistered page state");
                        page_state.session = session.clone();
                        pages.insert(page.clone(), Arc::new(AsyncMutex::new(page_state)));
                        Ok(session)
                    }
                    Err(RuntimeError::Unauthorized) => Err(MountError::SessionUnauthorized),
                    Err(RuntimeError::Addressing) => Err(MountError::Addressing),
                    Err(RuntimeError::ResourceLimit { resource, limit }) => {
                        Err(MountError::ResourceLimit { resource, limit })
                    }
                    Err(_) => Err(MountError::SessionUnavailable),
                }
            }
        };
        let session = match registration {
            Ok(session) => session,
            Err(error) => {
                let _ = state
                    .as_mut()
                    .expect("failed registration retains page state")
                    .component
                    .drop_component()
                    .await;
                return Err(error);
            }
        };
        Ok(MountedPage {
            page,
            connection,
            csrf,
            session,
            revision: 0,
            html,
            topics,
            assets: downgraded.unwrap_or(assets),
            chrome,
        })
    }
}

#[cfg(test)]
mod address_tests;
#[cfg(test)]
mod authorize_tests;
#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod connection_tests;
#[cfg(test)]
mod drop_tests;
#[cfg(test)]
mod error_tests;
#[cfg(test)]
mod lease_tests;
#[cfg(test)]
mod mount_tests;
#[cfg(test)]
mod navigation_tests;
#[cfg(test)]
mod notification_tests;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod realtime_tests;
#[cfg(test)]
mod redirect_tests;
#[cfg(test)]
mod remount_tests;
#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod resource_tests;
#[cfg(test)]
mod route_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod upload_tests;
