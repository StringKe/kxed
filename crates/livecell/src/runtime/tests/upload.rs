use super::support::Counter;
use super::*;
use crate::{UploadHandler, UploadedFile};
use std::sync::atomic::AtomicBool;

pub(super) fn credentials(mounted: &MountedPage) -> UploadCredentials {
    UploadCredentials {
        page: mounted.page.clone(),
        connection: mounted.connection.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        field: "field:avatar".to_string(),
        name: "头像.png".to_string(),
        content_type: "image/png".to_string(),
    }
}

#[tokio::test]
async fn upload_authenticates_page_and_delegates_storage() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    runtime.set_upload_handler(UploadHandler::new(|request| async move {
        assert_eq!(request.field, "field:avatar");
        assert_eq!(request.name, "头像.png");
        assert_eq!(request.bytes, b"png");
        assert_eq!(request.viewer.subject(), Some("alice"));
        Ok(UploadedFile {
            token: "stored/avatar".to_string(),
            name: request.name,
            content_type: request.content_type,
            size: request.bytes.len() as u64,
        })
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let uploaded = runtime
        .upload(credentials(&mounted), b"png".to_vec(), &viewer)
        .await
        .unwrap();
    assert_eq!(uploaded.token, "stored/avatar");
    assert_eq!(uploaded.size, 3);

    let mut stale = credentials(&mounted);
    stale.revision = 1;
    assert_eq!(
        runtime.upload(stale, Vec::new(), &viewer).await,
        Err(RuntimeError::Revision {
            expected: 0,
            actual: 1
        })
    );

    // 页面 A 的连接与 CSRF 凭据换上页面 B 的 token，不能把字节写到 B 名下。
    let other = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let mut crossed = credentials(&mounted);
    crossed.page = other.page.clone();
    assert_eq!(
        runtime.upload(crossed, b"png".to_vec(), &viewer).await,
        Err(RuntimeError::Unauthorized)
    );
}

#[tokio::test]
async fn upload_rejects_unconfigured_storage_and_oversized_bodies() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_upload_bytes: 2,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload(credentials(&mounted), b"abc".to_vec(), &viewer)
            .await,
        Err(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit: 2
        })
    );
    assert_eq!(
        runtime
            .upload(credentials(&mounted), b"a".to_vec(), &viewer)
            .await,
        Err(RuntimeError::UploadUnavailable)
    );
}

#[tokio::test]
async fn upload_after_the_handler_wrote_bytes_reports_a_race_not_a_missing_page() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let racer = runtime.clone();
    runtime.set_upload_handler(UploadHandler::new(move |request| {
        let racer = racer.clone();
        let page = request.page.clone();
        async move {
            // handler 运行期间 page 被回收：字节已写出，副作用已发生。
            let _ = racer.drop_page(&page).await;
            Ok(UploadedFile {
                token: "stored/avatar".to_string(),
                name: request.name,
                content_type: request.content_type,
                size: request.bytes.len() as u64,
            })
        }
    }));
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload(credentials(&mounted), b"png".to_vec(), &viewer)
            .await,
        Err(RuntimeError::UploadRaced)
    );
}

#[tokio::test]
async fn upload_authorize_and_commit_round_trip_through_the_pending_ticket_table() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let ticket = runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    let uploaded = UploadedFile {
        token: "stored/avatar".to_string(),
        name: "头像.png".to_string(),
        content_type: "image/png".to_string(),
        size: 3,
    };
    runtime
        .upload_commit(ticket, &uploaded, &viewer)
        .await
        .unwrap();
    // 票据一次性：commit 时字节已写入存储，重放或未知票据都是 UploadRaced，不诱导重传。
    assert_eq!(
        runtime.upload_commit(ticket, &uploaded, &viewer).await,
        Err(RuntimeError::UploadRaced)
    );
    assert_eq!(
        runtime.upload_commit(42, &uploaded, &viewer).await,
        Err(RuntimeError::UploadRaced)
    );
    // viewer 与 session 归属不一致时 authorize 拒绝。
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&mounted), &Viewer::authenticated("mallory"), 3)
            .await,
        Err(RuntimeError::Unauthorized)
    );
}

#[tokio::test]
async fn upload_authorize_refuses_new_tickets_when_the_pending_table_is_full() {
    let runtime = LivecellRuntime::default();
    runtime.set_host_limits(256 * 1024, 1).unwrap();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&mounted), &viewer, 3)
            .await,
        Err(RuntimeError::Busy {
            resource: "pending uploads"
        })
    );
}

#[tokio::test]
async fn upload_via_handler_runs_storage_without_a_local_page() {
    let runtime = LivecellRuntime::default();
    runtime.set_upload_handler(UploadHandler::new(|request| async move {
        assert_eq!(request.field, "field:avatar");
        assert_eq!(request.viewer.subject(), Some("alice"));
        Ok(UploadedFile {
            token: "shared/object".to_string(),
            name: request.name,
            content_type: request.content_type,
            size: request.bytes.len() as u64,
        })
    }));
    let viewer = Viewer::authenticated("alice");
    let credentials = UploadCredentials {
        page: "tagged-token-owned-elsewhere".to_string(),
        connection: "conn".to_string(),
        csrf: "csrf".to_string(),
        revision: 3,
        field: "field:avatar".to_string(),
        name: "avatar.png".to_string(),
        content_type: "image/png".to_string(),
    };
    let uploaded = runtime
        .upload_via_handler(credentials, b"png".to_vec(), &viewer)
        .await
        .unwrap();
    assert_eq!(uploaded.token, "shared/object");
    assert_eq!(uploaded.size, 3);
}

#[tokio::test]
async fn upload_via_handler_requires_a_handler_and_respects_the_byte_limit() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::authenticated("alice");
    let credentials = UploadCredentials {
        page: "p".to_string(),
        connection: "c".to_string(),
        csrf: "s".to_string(),
        revision: 0,
        field: "field:a".to_string(),
        name: "a.bin".to_string(),
        content_type: "application/octet-stream".to_string(),
    };
    assert_eq!(
        runtime
            .upload_via_handler(credentials.clone(), Vec::new(), &viewer)
            .await,
        Err(RuntimeError::UploadUnavailable)
    );
    runtime.set_upload_handler(UploadHandler::new(|_request| async move {
        Ok(UploadedFile {
            token: "t".to_string(),
            name: "n".to_string(),
            content_type: "text/plain".to_string(),
            size: 0,
        })
    }));
    let limit = runtime.config().max_upload_bytes;
    assert_eq!(
        runtime
            .upload_via_handler(credentials, vec![0u8; limit + 1], &viewer)
            .await,
        Err(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit
        })
    );
}

#[tokio::test]
async fn host_limits_replace_the_default_pending_upload_ceiling() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    // 宿主注入前生效的是 engine 默认 256，两张票都发得出。
    runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    runtime.set_host_limits(256 * 1024, 1).unwrap();
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&mounted), &viewer, 3)
            .await,
        Err(RuntimeError::Busy {
            resource: "pending uploads"
        })
    );
}

#[tokio::test]
async fn upload_handler_receives_trusted_page_and_field_context() {
    use crate::{current_upload_ctx, RenderSsr, UploadCtx};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    struct ContextUploadPage;
    impl LiveComponent for ContextUploadPage {
        fn render<'a>(&'a self, _ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
            crate::store::rendered::upload_page(Some("banners".to_owned()), Some("99".to_owned()));
            crate::store::rendered::upload_context(
                "field:banner_image",
                BTreeMap::from([("site_id".to_owned(), "42".to_owned())]),
            );
            crate::view! { <div>"upload"</div> }
        }
    }

    let runtime = LivecellRuntime::default();
    let seen = Arc::new(Mutex::new(Vec::<(UploadCtx, Option<UploadCtx>)>::new()));
    let seen_ref = seen.clone();
    runtime.set_upload_handler(UploadHandler::new_with_ctx(move |_req, ctx| {
        let seen_ref = seen_ref.clone();
        async move {
            let scoped = current_upload_ctx();
            seen_ref.lock().unwrap().push((ctx, scoped));
            Ok(UploadedFile {
                token: "banners/99.png".to_owned(),
                name: "banner.png".to_owned(),
                content_type: "image/png".to_owned(),
                size: 3,
            })
        }
    }));
    runtime
        .page("/admin/banners/99/edit", || ContextUploadPage)
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/admin/banners/99/edit", None, viewer.clone())
        .await
        .unwrap();
    let mut creds = credentials(&mounted);
    creds.field = "field:banner_image".to_owned();
    runtime
        .upload(creds.clone(), b"png".to_vec(), &viewer)
        .await
        .unwrap();
    runtime
        .upload_via_handler(creds, b"png".to_vec(), &viewer)
        .await
        .unwrap();

    let expected = UploadCtx {
        path: "/admin/banners/99/edit".to_owned(),
        resource: Some("banners".to_owned()),
        record_id: Some("99".to_owned()),
        metadata: BTreeMap::from([("site_id".to_owned(), "42".to_owned())]),
    };
    let captured = seen.lock().unwrap();
    assert_eq!(captured.len(), 2);
    for (arg_ctx, scoped_ctx) in captured.iter() {
        assert_eq!(arg_ctx, &expected);
        assert_eq!(scoped_ctx.as_ref(), Some(&expected));
    }
}
