//! `MailboxRouter` 的 parts（segmented metadata）路由行为验证。只构造裸 router，不经过完整 runtime，专注 admission/route/ask 四个 parts 方法的表选择与拒绝语义。

use super::*;
use kxed_runtime::fabric::{Dest, MAX_METADATA};
use std::sync::Mutex;

struct Owner;

fn bare_router() -> MailboxRouter {
    MailboxRouter {
        open: AtomicBool::new(true),
        task_eligible: true,
        work_intake: Arc::new(|| true),
        remote_task_rejects: Arc::new(ReceiverRejectMetrics::default()),
        tell: HashMap::new(),
        ask: HashMap::new(),
        tell_parts: HashMap::new(),
        ask_parts: HashMap::new(),
    }
}

fn envelope(kind: u16, payload: Bytes) -> Envelope {
    Envelope {
        id: 1,
        corr: 0,
        kind,
        dest: Dest::Local,
        payload,
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    }
}

#[test]
fn registered_tell_parts_kind_receives_full_metadata_and_payload() {
    let mut router = bare_router();
    let seen = Arc::new(Mutex::new(None));
    let seen_write = seen.clone();
    router
        .register_tell_parts(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            PluginId::of::<Owner>(),
            move |parts| {
                let (env, metadata) = parts.into_parts();
                *seen_write.lock().unwrap() = Some((metadata, env.payload));
                Ok(())
            },
        )
        .expect("register tell_parts");

    let parts = EnvelopeParts::segmented(
        envelope(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            Bytes::from_static(b"payload"),
        ),
        Bytes::from_static(b"metadata"),
    )
    .expect("segmented parts allowed for KIND_PLUGIN_SESSION");

    router
        .admit_parts(InboundMode::LocalTell, &parts)
        .expect("admitted");
    router.route_tell_parts(parts).expect("routed");

    let (metadata, payload) = seen.lock().unwrap().take().expect("handler ran");
    assert_eq!(metadata, Bytes::from_static(b"metadata"));
    assert_eq!(payload, Bytes::from_static(b"payload"));
}

#[tokio::test]
async fn registered_ask_parts_kind_receives_full_metadata_and_payload() {
    let mut router = bare_router();
    router
        .register_ask_parts(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            PluginId::of::<Owner>(),
            |parts| {
                Box::pin(async move {
                    let (env, metadata) = parts.into_parts();
                    ReplyParts::segmented(metadata, env.payload)
                        .map_err(|_| AskHandlerError::TooLarge)
                })
            },
        )
        .expect("register ask_parts");

    let parts = EnvelopeParts::segmented(
        envelope(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            Bytes::from_static(b"ask-payload"),
        ),
        Bytes::from_static(b"ask-metadata"),
    )
    .expect("segmented parts allowed for KIND_PLUGIN_SESSION");

    router
        .admit_parts(InboundMode::LocalAsk, &parts)
        .expect("admitted");
    let reply = router.on_ask_parts(parts).await.expect("reply");
    assert_eq!(reply.metadata(), &Bytes::from_static(b"ask-metadata"));
    assert_eq!(reply.payload(), &Bytes::from_static(b"ask-payload"));
}

/// 路由 handler 的 panic 在 handler 作用域内：hook 只记位置，payload 不经默认 hook 写到 stderr。
#[tokio::test]
async fn route_handler_panics_are_caught_inside_the_handler_scope() {
    use futures_util::FutureExt;
    use std::panic::AssertUnwindSafe;

    kxed_core::install_handler_panic_hook();
    let mut router = bare_router();
    router
        .register_ask_parts(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            PluginId::of::<Owner>(),
            |_parts| Box::pin(async { panic!("secret ask payload") }),
        )
        .expect("register ask_parts");
    router
        .register_tell_parts(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            PluginId::of::<Owner>(),
            |_parts| panic!("secret tell payload"),
        )
        .expect("register tell_parts");
    let parts = || {
        EnvelopeParts::segmented(
            envelope(
                kxed_runtime::fabric::KIND_PLUGIN_SESSION,
                Bytes::from_static(b"p"),
            ),
            Bytes::from_static(b"m"),
        )
        .expect("segmented parts allowed for KIND_PLUGIN_SESSION")
    };

    let asked = AssertUnwindSafe(router.on_ask_parts(parts()))
        .catch_unwind()
        .await;
    assert!(asked.is_err());
    assert!(kxed_core::take_handler_panic_location().is_some());

    let told = std::panic::catch_unwind(AssertUnwindSafe(|| router.route_tell_parts(parts())));
    assert!(told.is_err());
    assert!(kxed_core::take_handler_panic_location().is_some());
}

#[tokio::test]
async fn unregistered_kind_with_metadata_keeps_original_reject_behavior() {
    let router = bare_router();
    let kind = kxed_runtime::fabric::KIND_TASK_TIMER_HANDOFF;
    let parts = EnvelopeParts::segmented(
        envelope(kind, Bytes::from_static(b"payload")),
        Bytes::from_static(b"metadata"),
    )
    .expect("segmented parts allowed for task transport kind");

    assert_eq!(
        router.admit_parts(InboundMode::LocalTell, &parts),
        Err(Reject::NoRoute)
    );
    assert_eq!(
        router.admit_parts(InboundMode::LocalAsk, &parts),
        Err(Reject::NoRoute)
    );

    let mut for_admit_envelope = parts.clone();
    assert_eq!(
        router.admit_envelope_parts(InboundMode::LocalTell, &mut for_admit_envelope),
        Err(Reject::NoRoute)
    );

    assert_eq!(router.route_tell_parts(parts.clone()), Err(Reject::NoRoute));

    let ask_result = router.on_ask_parts(parts).await;
    assert_eq!(
        ask_result,
        Err(AskHandlerError::from(Bytes::from_static(NO_ROUTE_REPLY)))
    );
}

#[test]
fn same_kind_may_register_in_both_ask_and_tell_parts_tables() {
    let mut router = bare_router();
    let kind = kxed_runtime::fabric::KIND_PLUGIN_SESSION;
    let parts = EnvelopeParts::segmented(
        envelope(kind, Bytes::from_static(b"payload")),
        Bytes::from_static(b"metadata"),
    )
    .expect("segmented parts allowed for KIND_PLUGIN_SESSION");

    router
        .register_tell_parts(kind, PluginId::of::<Owner>(), |_parts| Ok(()))
        .expect("register tell_parts");

    assert_eq!(router.admit_parts(InboundMode::LocalTell, &parts), Ok(()));
    assert_eq!(
        router.admit_parts(InboundMode::LocalAsk, &parts),
        Err(Reject::NoRoute)
    );

    router
        .register_ask_parts(kind, PluginId::of::<Owner>(), |parts| {
            Box::pin(async move { ReplyParts::plain(parts.into_envelope().payload) })
        })
        .expect("register ask_parts on the same kind as tell_parts");

    assert_eq!(router.admit_parts(InboundMode::LocalAsk, &parts), Ok(()));
    assert_eq!(router.admit_parts(InboundMode::LocalTell, &parts), Ok(()));
}

#[test]
fn metadata_larger_than_max_metadata_is_rejected_before_reaching_the_router() {
    let oversized = Bytes::from(vec![0_u8; MAX_METADATA + 1]);
    let result = EnvelopeParts::segmented(
        envelope(
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            Bytes::from_static(b"payload"),
        ),
        oversized,
    );
    assert_eq!(result.err(), Some(Reject::TooLarge));
}

#[test]
fn closed_work_intake_rejects_new_remote_work_as_closed_but_keeps_resident_calls() {
    let mut router = bare_router();
    let intake = Arc::new(AtomicBool::new(true));
    let open = intake.clone();
    router.work_intake = Arc::new(move || open.load(Ordering::Acquire));
    let dispatch_kind = 4_242;
    for kind in [
        kxed_runtime::fabric::KIND_TASK_EXECUTE,
        kxed_runtime::fabric::KIND_RESIDENT_CALL,
        dispatch_kind,
    ] {
        router
            .register_ask(kind, PluginId::of::<Owner>(), |_envelope| {
                Box::pin(async { Ok(Bytes::new()) })
            })
            .expect("register ask");
    }
    let admit = |mode, kind| router.admit(mode, &envelope(kind, Bytes::new()));
    assert_eq!(admit(InboundMode::RemoteAsk, dispatch_kind), Ok(()));

    intake.store(false, Ordering::Release);
    for kind in [kxed_runtime::fabric::KIND_TASK_EXECUTE, dispatch_kind] {
        assert_eq!(admit(InboundMode::RemoteAsk, kind), Err(Reject::Closed));
        assert_eq!(admit(InboundMode::LocalAsk, kind), Ok(()));
    }
    assert_eq!(
        admit(
            InboundMode::RemoteAsk,
            kxed_runtime::fabric::KIND_RESIDENT_CALL
        ),
        Ok(())
    );
}

#[test]
fn a_drained_router_still_admits_presence_control_frames_but_rejects_business_tells() {
    let mut router = bare_router();
    let applied = Arc::new(Mutex::new(Vec::new()));
    for kind in [
        kxed_runtime::fabric::KIND_PRESENCE_PUT,
        kxed_runtime::fabric::KIND_PRESENCE_EVICT,
        kxed_runtime::fabric::KIND_PRESENCE_SYNC,
        kxed_runtime::fabric::KIND_EVENT,
    ] {
        let applied = applied.clone();
        router
            .register_admitted_tell(
                kind,
                PluginId::of::<Owner>(),
                move |_mode, _phase, envelope| {
                    applied.lock().unwrap().push(envelope.kind);
                    Ok(AdmissionStatus::Applied)
                },
                |_envelope| Ok(()),
            )
            .expect("register admitted tell");
    }
    router.open.store(false, Ordering::Release);

    for kind in [
        kxed_runtime::fabric::KIND_PRESENCE_PUT,
        kxed_runtime::fabric::KIND_PRESENCE_EVICT,
        kxed_runtime::fabric::KIND_PRESENCE_SYNC,
    ] {
        let mut envelope = envelope(kind, Bytes::from_static(b"presence"));
        router
            .admit_envelope(InboundMode::RemoteTell, &mut envelope)
            .expect("presence control frame is applied while draining");
        assert!(envelope.route_applied);
    }
    let mut business = envelope(
        kxed_runtime::fabric::KIND_EVENT,
        Bytes::from_static(b"event"),
    );
    assert_eq!(
        router.admit_envelope(InboundMode::RemoteTell, &mut business),
        Err(Reject::Busy)
    );
    let mut session = envelope(
        kxed_runtime::fabric::KIND_PLUGIN_SESSION,
        Bytes::from_static(b"lc"),
    );
    assert_eq!(
        router.admit_envelope(InboundMode::RemoteAsk, &mut session),
        Err(Reject::Closed),
        "a drained owner tells the Livecell entry node the command never ran"
    );
    assert_eq!(
        *applied.lock().unwrap(),
        vec![
            kxed_runtime::fabric::KIND_PRESENCE_PUT,
            kxed_runtime::fabric::KIND_PRESENCE_EVICT,
            kxed_runtime::fabric::KIND_PRESENCE_SYNC
        ]
    );
}
