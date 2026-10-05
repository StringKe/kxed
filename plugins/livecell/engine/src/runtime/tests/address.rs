use super::*;
use crate::{AssetDescriptor, AssetDescriptorSource, ComponentFuture, Effect, Viewer};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

struct PlainPage;

impl LiveComponent for PlainPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::default()
    }
}

struct StyledPage;

impl LiveComponent for StyledPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::default()
    }

    fn styles(&self) -> Vec<crate::Style> {
        vec![crate::style!(file: "assets/livecell.css")]
    }
}

/// 渲染期才出现的 file 资产：styles() 不声明，只在 render 输出里携带。
struct RenderStyledPage;

impl LiveComponent for RenderStyledPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::default().style(crate::style!(file: "assets/components.css"))
    }
}

fn is_lower_hex(token: &str) -> bool {
    !token.is_empty()
        && token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[tokio::test]
async fn default_addressing_mints_the_same_32_hex_tokens() {
    let runtime = LivecellRuntime::default();
    runtime.page("/plain", || PlainPage).unwrap();
    let mounted = runtime
        .mount("/plain", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(mounted.page.len(), 32);
    assert_eq!(mounted.session.len(), 32);
    assert!(is_lower_hex(&mounted.page));
    assert!(is_lower_hex(&mounted.session));
}

#[derive(Default)]
struct CountingAddressing(AtomicU64);

impl crate::PageAddressing for CountingAddressing {
    fn mint(&self) -> Result<String, crate::AddressError> {
        let sequence = self.0.fetch_add(1, Ordering::AcqRel) + 1;
        Ok(format!("{sequence:048x}"))
    }
}

#[tokio::test]
async fn injected_addressing_mints_page_and_session_tokens() {
    let runtime = LivecellRuntime::default();
    runtime.addressing(Arc::new(CountingAddressing::default()));
    runtime.page("/counted", || PlainPage).unwrap();
    let mounted = runtime
        .mount("/counted", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(mounted.page, format!("{:048x}", 1));
    assert_eq!(mounted.session, format!("{:048x}", 2));
}

struct UnavailableAddressing;

impl crate::PageAddressing for UnavailableAddressing {
    fn mint(&self) -> Result<String, crate::AddressError> {
        Err(crate::AddressError::Unavailable)
    }
}

#[tokio::test]
async fn unavailable_page_mint_aborts_mount_as_addressing_error() {
    let runtime = LivecellRuntime::default();
    runtime.addressing(Arc::new(UnavailableAddressing));
    runtime.page("/blocked", || PlainPage).unwrap();
    assert!(matches!(
        runtime.mount("/blocked", None, Viewer::anonymous()).await,
        Err(MountError::Addressing)
    ));
    assert!(runtime.inner.pages.lock().unwrap().is_empty());
}

/// page token 铸造成功而 session token 铸造失败，覆盖 session 调用点的错误映射。
struct SessionUnavailableAddressing(AtomicU64);

impl crate::PageAddressing for SessionUnavailableAddressing {
    fn mint(&self) -> Result<String, crate::AddressError> {
        if self.0.fetch_add(1, Ordering::AcqRel) == 0 {
            Ok("a".repeat(32))
        } else {
            Err(crate::AddressError::Unavailable)
        }
    }
}

#[tokio::test]
async fn unavailable_session_mint_aborts_mount_as_addressing_error() {
    let runtime = LivecellRuntime::default();
    runtime.addressing(Arc::new(SessionUnavailableAddressing(AtomicU64::new(0))));
    runtime.page("/blocked", || PlainPage).unwrap();
    assert!(matches!(
        runtime.mount("/blocked", None, Viewer::anonymous()).await,
        Err(MountError::Addressing)
    ));
    assert!(runtime.inner.pages.lock().unwrap().is_empty());
    assert!(runtime.inner.sessions.lock().unwrap().is_empty());
}

/// 集群里另一个节点从没 mount 过这个页面，也要能按 URL 服务它渲染期带出的 file 资产。
#[tokio::test]
async fn component_file_assets_resolve_by_url_without_any_mount() {
    let runtime = LivecellRuntime::default();
    runtime.page("/styled", || StyledPage).unwrap();
    let hashed = |source: crate::AssetSource| {
        let crate::AssetSource::File {
            logical_path,
            content,
        } = source
        else {
            unreachable!("file macro builds file sources");
        };
        let path = logical_path.strip_prefix("assets/").unwrap_or(logical_path);
        (
            format!("{:016x}/{path}", crate::content_hash(content)),
            content,
        )
    };
    for source in [
        crate::style!(file: "assets/livecell.css").source,
        crate::style!(file: "assets/components.css").source,
    ] {
        let (url, content) = hashed(source);
        assert_eq!(runtime.asset(&url), Some(content), "{url}");
    }
    assert_eq!(runtime.asset("livecell.css"), None);
}

#[tokio::test]
async fn render_time_file_assets_stay_file_urls() {
    let runtime = LivecellRuntime::default();
    runtime.page("/rendered", || RenderStyledPage).unwrap();
    let mounted = runtime
        .mount("/rendered", None, Viewer::anonymous())
        .await
        .unwrap();
    let descriptors = mounted.assets.descriptors();
    assert_eq!(descriptors.len(), 1);
    assert!(matches!(
        &descriptors[0],
        AssetDescriptor::Style {
            source: AssetDescriptorSource::File { .. },
            ..
        }
    ));
}

#[tokio::test]
async fn injected_relay_receives_frames_carrying_the_delivery() {
    let runtime = LivecellRuntime::default();
    let frames: Arc<Mutex<Vec<RelayFrame>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&frames);
    runtime.cluster_relay(ClusterRelay::new(move |frame| {
        sink.lock().unwrap().push(frame);
    }));
    let delivery = Arc::new(EffectDelivery::morph(
        "page-a",
        Html::dangerously_from_raw("<p>hi</p>"),
    ));
    runtime
        .inner
        .relay_delivery(RelayTarget::Topic("widgets".to_string()), &delivery);
    let received = frames.lock().unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].target,
        RelayTarget::Topic("widgets".to_string())
    );
    assert_eq!(
        received[0].delivery.effect,
        Effect::Morph {
            target: "page-a".to_string(),
            html: "<p>hi</p>".to_string(),
        }
    );
    assert_eq!(received[0].delivery.assets, delivery.assets);
    assert!(Arc::ptr_eq(&received[0].delivery, &delivery));
}

#[tokio::test]
async fn missing_relay_makes_fanout_a_no_op() {
    let runtime = LivecellRuntime::default();
    let delivery = Arc::new(EffectDelivery::morph(
        "page-a",
        Html::dangerously_from_raw("<p>hi</p>"),
    ));
    runtime.inner.relay_delivery(RelayTarget::All, &delivery);
}

#[tokio::test]
async fn has_session_only_reports_sessions_this_process_minted() {
    let runtime = LivecellRuntime::default();
    runtime.page("/plain", || PlainPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/plain", None, viewer.clone()).await.unwrap();
    assert!(runtime.has_session(&mounted.session));
    // 伪造的 cookie 与已摘除的 session 都必须报 false，否则宿主无法拒绝
    // 『由客户端指定承载节点』的转发请求。
    assert!(!runtime.has_session("0123456789abcdef0123456789abcdef"));
    assert!(!runtime.has_session(""));
    runtime.drop_page(&mounted.page).await.unwrap();
    assert!(!runtime.has_session(&mounted.session));
}
