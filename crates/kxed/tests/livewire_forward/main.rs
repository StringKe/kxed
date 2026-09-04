#![cfg(feature = "livewire")]

mod admission;
mod hardening;
mod support;

use kxed::plugins::livewire::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivewirePlugin,
    MountContext, RenderContext, UploadHandler, UploadedFile,
};
use std::sync::{Arc, Mutex};
use support::{
    config_with, event_body, get_metrics, metric_value, mount_page, peer_fabric, peer_tag,
    post_message, remount_body, request, upload_request, wait_convergence,
};

struct ForwardPage;

impl LiveComponent for ForwardPage {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("forward-marker")
    }
}

fn plugin() -> LivewirePlugin {
    LivewirePlugin::new()
        .page("/forward", || ForwardPage)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n1_without_forward_keeps_today_behavior() {
    let running = support::start_app(config_with(&[]), plugin()).await;

    let (token, connection, csrf, _) = mount_page(running.http).await;
    assert_eq!(token.len(), 32, "N=1 token stays 32 hex");

    let dead = post_message(
        running.http,
        &event_body("0123456789abcdef0123456789abcdef", "conn", "csrf", 0),
    )
    .await;
    assert_eq!(dead.status, 404, "{}", dead.body);
    let remount = post_message(running.http, &remount_body(&token, &connection, &csrf)).await;
    assert_eq!(remount.status, 422, "{}", remount.body);

    let metrics = get_metrics(running.http).await;
    assert_eq!(
        metric_value(&metrics, "kxed_livewire_locate_total{result=\"local\"}"),
        Some(0),
        "forward 关闭时不产生任何 locate 记录"
    );
    assert_eq!(
        metric_value(&metrics, "kxed_livewire_locate_total{result=\"foreign\"}"),
        Some(0)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recovery_on_in_single_process_turns_dead_pages_into_remount_signals() {
    let running = support::start_app(
        config_with(&[("livewire.recovery", serde_json::json!(true))]),
        plugin(),
    )
    .await;

    let dead = post_message(
        running.http,
        &event_body("0123456789abcdef0123456789abcdef", "conn", "csrf", 9),
    )
    .await;
    assert_eq!(dead.status, 200, "{}", dead.body);
    assert!(dead.body.contains("\"kind\":\"remount\""), "{}", dead.body);
    assert!(dead.body.contains("\"reason\":\"gone\""), "{}", dead.body);
    assert!(dead.body.contains("\"revision\":9"), "{}", dead.body);
    // 浏览器靠回显的 event_id 让在途命令失败：缺了它 remount 命令发不出去。
    assert!(dead.body.contains("\"event_id\":\"e1\""), "{}", dead.body);

    // forward 关闭时归址不存在，重挂必须在本机真正执行：再回一条同样的信号
    // 会让浏览器原地打转直到命令泵进入 fatal。
    let (token, connection, csrf, _) = mount_page(running.http).await;
    let remounted = post_message(running.http, &remount_body(&token, &connection, &csrf)).await;
    assert_eq!(remounted.status, 200, "{}", remounted.body);
    assert!(
        remounted.body.contains("\"kind\":\"morph\""),
        "{}",
        remounted.body
    );
    assert!(
        !remounted.body.contains("\"kind\":\"remount\""),
        "{}",
        remounted.body
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forward_without_public_connections_fails_closed() {
    let result = kxed::App::new()
        .runtime_config(config_with(&[
            ("server.public.enabled", serde_json::json!(false)),
            ("livewire.forward.enabled", serde_json::json!(true)),
        ]))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin())
        .start()
        .await;
    let error = match result {
        Err(error) => error.to_string(),
        Ok(_) => panic!("must fail closed without PUBLIC_CONNECTIONS"),
    };
    assert!(error.contains("PUBLIC_CONNECTIONS"), "{error}");
    assert!(error.contains("server.public.enabled"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clustered_forward_sends_foreign_messages_to_the_owner_node() {
    let peer = peer_fabric(0xBEEF).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = support::start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin(),
    )
    .await;

    let (token, _, _, _) = mount_page(running.http).await;
    assert_eq!(token.len(), 48, "clustered token carries the pinned tag");

    let metrics = get_metrics(running.http).await;
    assert!(metric_value(&metrics, "kxed_livewire_locate_total{result=\"local\"}") >= Some(1));

    let foreign_token = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut forwarded = None;
    while tokio::time::Instant::now() < deadline {
        let response =
            post_message(running.http, &event_body(&foreign_token, "conn", "csrf", 3)).await;
        if response.status == 200 {
            forwarded = Some(response);
            break;
        }
        assert_eq!(response.status, 503, "unconverged cluster stays retryable");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let response = forwarded.expect("forwarded message eventually served");
    assert_eq!(response.body, "canned-owner-reply", "{}", response.body);

    let metrics = get_metrics(running.http).await;
    assert!(metric_value(&metrics, "kxed_livewire_locate_total{result=\"foreign\"}") >= Some(1));
    assert!(
        metric_value(
            &metrics,
            "kxed_livewire_forward_total{op=\"message\",outcome=\"ok\"}"
        ) >= Some(1)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_pinned_tags_are_retryable_then_remountable() {
    let peer = peer_fabric(0xBEEF + 1).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = support::start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
            ("livewire.forward.gone_grace", serde_json::json!("500ms")),
        ]),
        plugin(),
    )
    .await;

    // 视图未验证满 gone_grace：缺席 tag 只能是可重试的 503，绝不洗成重挂。
    let ghost = format!("{}0123456789abcdef0123456789abcdef", "a1a2a3a4a5a6a7a8");
    let unsettled = post_message(running.http, &event_body(&ghost, "conn", "csrf", 7)).await;
    assert_eq!(unsettled.status, 503, "{}", unsettled.body);
    assert!(unsettled.headers.contains("retry-after: 1"));

    // 等本机视图消化掉 peer 的加入并走完 gone_grace：缺席 tag 最终判 Gone，
    // 且中间过程永远停留在可重试的 503 上，绝不提前洗成重挂。
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let gone = post_message(running.http, &event_body(&ghost, "conn", "csrf", 7)).await;
        if gone.status == 200 {
            assert!(gone.body.contains("\"kind\":\"remount\""), "{}", gone.body);
            assert!(gone.body.contains("\"reason\":\"gone\""), "{}", gone.body);
            assert!(gone.body.contains(&ghost), "{}", gone.body);
            assert!(gone.body.contains("\"revision\":7"), "{}", gone.body);
            break;
        }
        assert_eq!(gone.status, 503, "{}", gone.body);
        assert!(
            tokio::time::Instant::now() < deadline,
            "ghost tag never reached the Gone verdict"
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owner_side_inbound_serves_render_over_the_mesh() {
    let peer = peer_fabric(0xBEEF + 2).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = support::start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin(),
    )
    .await;
    wait_convergence(&peer).await;
    let app_node = *peer
        .live_nodes()
        .iter()
        .find(|node| **node != peer.local_id())
        .expect("app node is visible from the peer");

    let header = r#"{"version":1,"epoch":[0,0,0,0,0,0,0,0],"op":"Render","channel":0,"subject":null,"tenant":null}"#;
    let payload = r#"{"path":"/forward","query":null,"session":null}"#;
    let reply = peer
        .ask_segmented(
            kxed_fabric::Dest::Node(app_node),
            kxed_fabric::KIND_LIVEWIRE,
            bytes::Bytes::from(header),
            bytes::Bytes::from(payload),
            std::time::Duration::from_secs(5),
        )
        .await
        .expect("owner answers the render ask");
    let (metadata, body) = reply.into_parts();
    let metadata = String::from_utf8(metadata.to_vec()).unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert!(metadata.contains("\"Inline\""), "{metadata}");
    assert!(metadata.contains("\"http_status\":200"), "{metadata}");
    assert!(body.contains("forward-marker"), "{body}");
    assert!(body.contains("data-livewire-page"), "{body}");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forward_on_in_a_single_process_mints_pinned_tokens_but_stays_local() {
    let running = support::start_app(
        config_with(&[("livewire.forward.enabled", serde_json::json!(true))]),
        plugin(),
    )
    .await;

    let (token, connection, csrf, _) = mount_page(running.http).await;
    assert_eq!(token.len(), 48, "addressing is injected when forward is on");

    let own = post_message(running.http, &event_body(&token, &connection, &csrf, 0)).await;
    assert_eq!(own.status, 200, "{}", own.body);
    let metrics = get_metrics(running.http).await;
    assert!(metric_value(&metrics, "kxed_livewire_locate_total{result=\"local\"}") >= Some(1));
    assert_eq!(
        metric_value(&metrics, "kxed_livewire_locate_total{result=\"foreign\"}"),
        Some(0)
    );
    running.shutdown().await.unwrap();
}

fn plugin_with_upload_handler(handler: UploadHandler) -> LivewirePlugin {
    LivewirePlugin::new()
        .page("/forward", || ForwardPage)
        .unwrap()
        .upload_handler(handler)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_upload_runs_the_handler_locally_and_commits_with_the_owner() {
    let writes: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let peer = peer_fabric(0xBEEF).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let handler_writes = writes.clone();
    let running = support::start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin_with_upload_handler(UploadHandler::new(move |request| {
            let writes = handler_writes.clone();
            async move {
                writes.lock().unwrap().push(request.name.clone());
                Ok(UploadedFile {
                    token: "shared/object".to_string(),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        })),
    )
    .await;

    let foreign_page = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let body = "png-bytes";
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let response = loop {
        let response = request(running.http, &upload_request(&foreign_page, body)).await;
        if response.status == 200 {
            break response;
        }
        assert_eq!(response.status, 503, "unconverged cluster stays retryable");
        assert!(
            tokio::time::Instant::now() < deadline,
            "cluster did not converge"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert!(
        response.body.contains("\"token\":\"shared/object\""),
        "{}",
        response.body
    );
    assert_eq!(*writes.lock().unwrap(), vec!["avatar.png".to_string()]);
    let metrics = get_metrics(running.http).await;
    assert!(
        metric_value(
            &metrics,
            "kxed_livewire_forward_total{op=\"upload_auth\",outcome=\"ok\"}"
        ) >= Some(1)
    );
    assert!(
        metric_value(
            &metrics,
            "kxed_livewire_forward_total{op=\"upload_commit\",outcome=\"ok\"}"
        ) >= Some(1)
    );
    running.shutdown().await.unwrap();
}
