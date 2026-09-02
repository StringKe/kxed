use crate::{
    ClientKind, Html, HtmlDiv, LiveComponent, MountContext, NotificationRenderer, RenderContext,
    RenderOperation, ServerMessage, ToHtml, Viewer,
};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

#[cfg(test)]
use crate::{ClientMessage, ComponentEvent, Effect, EventContext, PROTOCOL_VERSION};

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
mod push_response;
mod query;
mod realtime;
mod retired;
mod routes;
mod session;
mod upload;
use model::{navigation_target, opaque_token};
pub use model::{LivewireLimits, MountError, MountedPage, RuntimeError};
use routes::RouteRegistry;
use session::SessionState;
pub use session::{ConnectedPage, SessionPush};
pub use upload::UploadCredentials;

type ComponentFactory = Arc<dyn Fn() -> Box<dyn LiveComponent> + Send + Sync>;

#[derive(Clone)]
pub struct LivewireRuntime {
    inner: Arc<RuntimeInner>,
}

struct RuntimeInner {
    config: LivewireLimits,
    accepting: AtomicBool,
    routes: Mutex<RouteRegistry>,
    pages: Mutex<HashMap<String, Arc<AsyncMutex<PageState>>>>,
    sessions: Mutex<HashMap<String, SessionState>>,
    notification_renderer: Mutex<NotificationRenderer>,
    topic_authorizer: Mutex<crate::TopicAuthorizer>,
    upload_handler: Mutex<Option<crate::UploadHandler>>,
    assets: Mutex<crate::Assets>,
    retired: Mutex<VecDeque<retired::RetiredEvent>>,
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
        self.mount_internal(path, query, viewer, None, None).await
    }

    pub async fn mount_in_session(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
    ) -> Result<MountedPage, MountError> {
        self.mount_internal(path, query, viewer, session, None)
            .await
    }

    async fn mount_internal(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
        replacing_page: Option<&str>,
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
        let page = opaque_token().map_err(|_| MountError::Entropy)?;
        let connection = opaque_token().map_err(|_| MountError::Entropy)?;
        let csrf = opaque_token().map_err(|_| MountError::Entropy)?;
        let mut component = (matched.factory)();
        let mut context = MountContext::new(path, matched.pattern, matched.params, query, &viewer);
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
        let html = render_page(
            component.as_ref(),
            RenderContext::new(&page, 0),
            &viewer,
            RenderOperation::Mount,
            &serde_json::Value::Object(Default::default()),
        );
        let mut assets = crate::Assets::default()
            .styles(component.styles())
            .scripts(component.scripts());
        assets.extend(html.assets());
        let descriptors = assets.descriptors();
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
            assets,
        })
    }
}

fn render_page(
    component: &dyn LiveComponent,
    context: RenderContext<'_>,
    viewer: &Viewer,
    operation: RenderOperation,
    field_store: &serde_json::Value,
) -> Html {
    let page = context.component_id();
    let schema_state = crate::schema::store::merge_schema(component.schema_state(), field_store);
    let body = component.render(context.with_schema(&schema_state, viewer, operation));
    HtmlDiv::new()
        .id(format!("lw-{page}"))
        .data("livewire-id", page)
        .child(body)
        .to_html()
}

#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod connection_tests;
#[cfg(test)]
mod drop_tests;
#[cfg(test)]
mod field_store_tests;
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
