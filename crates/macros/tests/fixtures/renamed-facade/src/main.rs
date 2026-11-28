//! 不 glob 导入 prelude：`#[backend::tokio::main]` 必须在 `tokio` 不在作用域时也能展开。
use backend::event::{AppCtxEvent, Event};
use backend::{event, on};

mod payloads;

#[event]
struct FacadeEvent {
    value: u8,
}

#[on(FacadeEvent)]
async fn consume(_ctx: &backend::AppCtx, _event: FacadeEvent) {}

#[backend::query(name = "facade.health", public, get = "/facade/health")]
async fn facade_health(_ctx: &backend::AppCtx) -> Result<u8, backend::AppErr> {
    Ok(1)
}

#[backend::tokio::main(flavor = "current_thread")]
async fn main() {
    payloads::round_trips();
    let identity = FacadeEvent::NAME;
    backend::tokio::task::yield_now().await;
    assert!(
        backend::__private::__inventory::iter::<backend::__private::EventCodecRegistration>
            .into_iter()
            .any(|registration| registration.name == identity)
    );
    assert!(
        backend::__private::__inventory::iter::<backend::__private::EventOn>
            .into_iter()
            .any(|registration| registration.event == identity)
    );
    assert!(
        backend::__private::__inventory::iter::<backend::__private::__WireShape>
            .into_iter()
            .any(
                |shape| shape.surface == backend::__private::__WireSurface::Event
                    && shape.identity == identity
                    && shape.shape == FacadeEvent::__KXED_EVENT_SHAPE
            )
    );
    let ctx = backend::AppCtx::new(backend::plugin::AppState::default());
    let closed = ctx
        .emit(FacadeEvent { value: 7 })
        .await
        .expect_err("no EventService is installed");
    assert_eq!(closed.reject(), Some(backend::error::Reject::Closed));
    assert!(backend::procedure::find("facade.health").is_some());
}

#[test]
fn renamed_dependency_owns_macro_expansion() {
    main();
}
