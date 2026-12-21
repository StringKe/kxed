mod merge;

pub(crate) use merge::merge_kxed_context;

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use kxed_core::AppCtx;
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

/// 每次经 `AppCtxTemplates` 渲染前执行的自定义请求上下文扩展回调。
pub(crate) type ContextExtender = Arc<dyn Fn(&AppCtx, &mut Map<String, Value>) + Send + Sync>;

#[cfg(feature = "auth")]
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct TemplateUserView {
    pub(crate) id: String,
    pub(crate) actor_type: String,
    pub(crate) roles: Vec<String>,
}

/// 单次 HTTP 请求在 `ApplicationHooks` 层捕获的只读模板上下文快照。
#[derive(Default)]
pub(crate) struct RequestTemplateData {
    pub(crate) path: Option<String>,
    pub(crate) template_namespace: Option<String>,
    #[cfg(feature = "i18n")]
    pub(crate) locale: Option<kxed_i18n::Locale>,
    #[cfg(feature = "i18n")]
    pub(crate) fallback_locale: Option<kxed_i18n::Locale>,
    #[cfg(feature = "i18n")]
    pub(crate) locales: Vec<String>,
    #[cfg(feature = "i18n")]
    pub(crate) catalog: Option<Arc<kxed_i18n::Catalog>>,
    #[cfg(feature = "i18n")]
    pub(crate) site_catalog: Option<Arc<kxed_i18n::Catalog>>,
    #[cfg(feature = "auth")]
    pub(crate) user: Option<TemplateUserView>,
    #[cfg(feature = "session")]
    pub(crate) csrf_token: Option<String>,
    #[cfg(feature = "session")]
    pub(crate) flash: Option<Map<String, Value>>,
    #[cfg(feature = "session")]
    pub(crate) old: Option<Value>,
}

/// 同步模板渲染期间 `t()` 所需的站点分层词库运行态。
#[cfg(feature = "i18n")]
pub(crate) struct I18nRenderRuntime {
    pub(crate) locale: kxed_i18n::Locale,
    pub(crate) fallback_locale: kxed_i18n::Locale,
    pub(crate) catalog: Arc<kxed_i18n::Catalog>,
    pub(crate) site_catalog: Option<Arc<kxed_i18n::Catalog>>,
}

/// 同步模板渲染期间供内建函数（`t`、`route`、`has_role`、`can`、`feature_enabled`）读取的运行态。
pub(crate) struct RenderRuntime {
    pub(crate) ctx: AppCtx,
    #[cfg(feature = "i18n")]
    pub(crate) i18n: Option<I18nRenderRuntime>,
}

thread_local! {
    static CURRENT_REQUEST: RefCell<Option<Arc<RequestTemplateData>>> = const { RefCell::new(None) };
    static CURRENT_RENDER: RefCell<Option<Arc<RenderRuntime>>> = const { RefCell::new(None) };
}

struct RequestDataGuard(Option<Arc<RequestTemplateData>>);

impl RequestDataGuard {
    fn enter(data: Arc<RequestTemplateData>) -> Self {
        let previous = CURRENT_REQUEST.with(|slot| slot.replace(Some(data)));
        Self(previous)
    }
}

impl Drop for RequestDataGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT_REQUEST.with(|slot| {
            let _ = slot.replace(previous);
        });
    }
}

struct WithRequestData<F> {
    data: Arc<RequestTemplateData>,
    inner: Pin<Box<F>>,
}

impl<F: Future> Future for WithRequestData<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let _guard = RequestDataGuard::enter(Arc::clone(&self.data));
        self.inner.as_mut().poll(cx)
    }
}

struct RenderRuntimeGuard(Option<Arc<RenderRuntime>>);

impl RenderRuntimeGuard {
    fn enter(runtime: Arc<RenderRuntime>) -> Self {
        let previous = CURRENT_RENDER.with(|slot| slot.replace(Some(runtime)));
        Self(previous)
    }
}

impl Drop for RenderRuntimeGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT_RENDER.with(|slot| {
            let _ = slot.replace(previous);
        });
    }
}

pub(crate) fn current_request_data() -> Option<Arc<RequestTemplateData>> {
    CURRENT_REQUEST.with(|slot| slot.borrow().clone())
}

/// 在同步渲染期间绑定请求级模板数据快照（供位于 `request_ctx` 外侧的 `ErrorPages` 复用），离开作用域时自动恢复。
pub(crate) fn with_request_data_sync<R>(
    data: Arc<RequestTemplateData>,
    f: impl FnOnce() -> R,
) -> R {
    let _guard = RequestDataGuard::enter(data);
    f()
}

/// 同步从 HTTP 请求提取路径、站点命名空间与协商语言快照，供 `ErrorPages` 在外层 4xx/5xx 渲染时保留语言与路径上下文。
pub(crate) fn extract_request_data_sync(request: &Request) -> RequestTemplateData {
    let path = request.uri().path().to_owned();
    let template_namespace = kxed_web_site::SitePolicy::from_extensions(request.extensions())
        .and_then(|policy| policy.template.namespace.clone());
    #[cfg(feature = "i18n")]
    let i18n_fields = extract_i18n_fields(request);
    #[cfg(any(feature = "i18n", feature = "auth", feature = "session"))]
    let mut data = RequestTemplateData {
        path: Some(path),
        template_namespace,
        ..RequestTemplateData::default()
    };
    #[cfg(not(any(feature = "i18n", feature = "auth", feature = "session")))]
    let data = RequestTemplateData {
        path: Some(path),
        template_namespace,
    };
    #[cfg(feature = "i18n")]
    if let Some(i18n) = i18n_fields {
        data.locale = Some(i18n.locale);
        data.fallback_locale = Some(i18n.fallback_locale);
        data.locales = i18n.locales;
        data.catalog = i18n.catalog;
        data.site_catalog = i18n.site_catalog;
    }
    data
}

pub(crate) fn with_current_render<R>(f: impl FnOnce(Option<&RenderRuntime>) -> R) -> R {
    CURRENT_RENDER.with(|slot| {
        let borrowed = slot.borrow();
        f(borrowed.as_deref())
    })
}

/// 在同步渲染期间绑定 [`RenderRuntime`]，离开作用域或 panic 时自动恢复原值。
pub(crate) fn with_render_runtime<R>(ctx: &AppCtx, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "i18n")]
    let request = current_request_data();
    #[cfg(feature = "i18n")]
    let i18n = merge::resolve_i18n_runtime(ctx, request.as_deref());
    let runtime = Arc::new(RenderRuntime {
        ctx: ctx.clone(),
        #[cfg(feature = "i18n")]
        i18n,
    });
    let _guard = RenderRuntimeGuard::enter(runtime);
    f()
}

/// `HttpStage::ApplicationHooks` 中间件：只读采集当前请求的 path、站点模板命名空间、语言与词库域、脱敏身份与会话闪存，并绑定到本次请求作用域。
pub(crate) async fn middleware(request: Request, next: Next) -> Response {
    // `Request<Body>` 不是 `Sync`，借用它跨 `.await` 会导致 future 失去 `Send`；同步先提取所需句柄再执行异步读取。
    let path = request.uri().path().to_owned();
    let template_namespace = kxed_web_site::SitePolicy::from_extensions(request.extensions())
        .and_then(|policy| policy.template.namespace.clone());
    #[cfg(feature = "i18n")]
    let i18n_fields = extract_i18n_fields(&request);
    #[cfg(feature = "auth")]
    let auth_ctx = AppCtx::from_extensions(request.extensions()).ok();
    #[cfg(feature = "session")]
    let session = crate::session::Session::from_extensions(request.extensions()).ok();

    let data = Arc::new(
        collect_request_data(
            path,
            template_namespace,
            #[cfg(feature = "i18n")]
            i18n_fields,
            #[cfg(feature = "auth")]
            auth_ctx,
            #[cfg(feature = "session")]
            session,
        )
        .await,
    );
    WithRequestData {
        data,
        inner: Box::pin(next.run(request)),
    }
    .await
}

#[cfg(feature = "i18n")]
struct ExtractedI18n {
    locale: kxed_i18n::Locale,
    fallback_locale: kxed_i18n::Locale,
    locales: Vec<String>,
    catalog: Option<Arc<kxed_i18n::Catalog>>,
    site_catalog: Option<Arc<kxed_i18n::Catalog>>,
}

#[cfg(feature = "i18n")]
fn extract_i18n_fields(request: &Request) -> Option<ExtractedI18n> {
    let ctx = AppCtx::from_extensions(request.extensions()).ok()?;
    let setup = ctx.state::<crate::i18n::LanguageSetup>()?;
    let language = crate::i18n::RequestLanguage::negotiate_for_http(
        setup,
        request.headers(),
        Some(request.uri().path()),
        request.uri().query(),
        request.extensions(),
    );
    let locales = language
        .effective_supported()
        .iter()
        .map(|locale| locale.as_str().to_owned())
        .collect();
    Some(ExtractedI18n {
        locale: language.locale().clone(),
        fallback_locale: language.effective_default_locale().clone(),
        locales,
        catalog: language.language().shared_catalog(),
        site_catalog: language.site_catalog(),
    })
}

async fn collect_request_data(
    path: String,
    template_namespace: Option<String>,
    #[cfg(feature = "i18n")] i18n_fields: Option<ExtractedI18n>,
    #[cfg(feature = "auth")] auth_ctx: Option<AppCtx>,
    #[cfg(feature = "session")] session: Option<crate::session::Session>,
) -> RequestTemplateData {
    #[cfg(any(feature = "i18n", feature = "auth", feature = "session"))]
    let mut data = RequestTemplateData {
        path: Some(path),
        template_namespace,
        ..RequestTemplateData::default()
    };
    #[cfg(not(any(feature = "i18n", feature = "auth", feature = "session")))]
    let data = RequestTemplateData {
        path: Some(path),
        template_namespace,
    };

    #[cfg(feature = "i18n")]
    if let Some(i18n) = i18n_fields {
        data.locale = Some(i18n.locale);
        data.fallback_locale = Some(i18n.fallback_locale);
        data.locales = i18n.locales;
        data.catalog = i18n.catalog;
        data.site_catalog = i18n.site_catalog;
    }

    #[cfg(feature = "auth")]
    if let Some(ctx) = auth_ctx {
        if let Some(identity) = ctx.identity() {
            data.user = Some(TemplateUserView {
                id: identity.subject().to_owned(),
                actor_type: identity.guard().as_str().to_owned(),
                roles: Vec::new(),
            });
        }
    }

    #[cfg(feature = "session")]
    if let Some(session) = session {
        collect_session_data(&session, &mut data).await;
    }

    data
}

#[cfg(feature = "session")]
async fn collect_session_data(session: &crate::session::Session, data: &mut RequestTemplateData) {
    const FLASH_KEY: &str = "kxed.session.flash";
    const AGED_FLASH_KEY: &str = "kxed.session.flash_aged";
    const INPUT_FLASH: &str = "kxed.input";

    if session.id().is_none() {
        return;
    }
    data.csrf_token = session
        .get::<String>(crate::session::CSRF_SESSION_KEY)
        .await
        .ok()
        .flatten();

    let mut merged = Map::new();
    for slot in [AGED_FLASH_KEY, FLASH_KEY] {
        if let Ok(Some(Value::Object(entries))) = session.get_value(slot).await {
            for (key, value) in entries {
                merged.insert(key, value);
            }
        }
    }
    if let Some(Value::Object(mut input_flash)) = merged.remove(INPUT_FLASH) {
        if let Some(old) = input_flash.remove("input") {
            data.old = Some(old);
        }
    }
    if !merged.is_empty() {
        data.flash = Some(merged);
    }
}
