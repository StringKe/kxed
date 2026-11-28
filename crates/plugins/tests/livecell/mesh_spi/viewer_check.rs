//! owner 侧不信任 mesh 头里的已认证 viewer：guard、subject、tenant 与认证记录 ID 必须对得上本机 auth store 里的一条有效记录，否则不建页、不执行命令。

use crate::scripted::{plugin, ScriptedMesh};
use bytes::Bytes;
use kxed_core::testing::PluginHarness;
use kxed_plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed_plugins::livecell::mesh::{MeshInbound, OwnerId};
use kxed_plugins::livecell::LivecellInbound;
use serde_json::{json, Value};
use std::sync::Arc;

const PEER: OwnerId = OwnerId::new(9);

/// 被测对象是认证记录与 viewer 的比对，账户本身总是有效。
struct Anyone;

impl AuthSessionValidator for Anyone {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

async fn render(inbound: &Arc<LivecellInbound>, viewer: Value) -> Value {
    let mut header = json!({"version": 6, "epoch": [1, 2, 3, 4, 5, 6, 7, 8], "op": "Render",
        "channel": 0, "guard": null, "subject": null, "tenant": null, "auth_session": null});
    for (key, value) in viewer.as_object().expect("viewer fields") {
        header[key] = value.clone();
    }
    let payload = json!({"path": "/probe", "query": null, "session": null});
    let reply = inbound
        .clone()
        .on_ask_parts(MeshInbound::new(
            Some(PEER),
            Bytes::from(header.to_string()),
            Bytes::from(payload.to_string()),
        ))
        .await
        .expect("inbound reply");
    serde_json::from_slice(reply.header()).expect("reply header")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forwarded_viewers_must_match_a_live_authentication_record() {
    let livecell = plugin();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Arc::new(Anyone)))
        .plugin(livecell)
        .boot()
        .await
        .expect("boot auth and livecell");
    let inbound = running.require_state::<LivecellInbound>().unwrap();
    let guards = running.require_state::<AuthGuards>().unwrap();
    let issued = guards
        .get("user")
        .expect("the default guard keeps records")
        .issue_token(
            AuthPrincipal::new("7").with_tenant("acme"),
            LoginOptions::default(),
        )
        .await
        .expect("issue a token");
    let id = issued.session.id.clone();
    let genuine = json!({"guard": "user", "subject": "7", "tenant": "acme", "auth_session": id});

    let reply = render(&inbound, genuine.clone()).await;
    assert_eq!(reply["Inline"]["http_status"], 200, "{reply}");
    let pages = runtime.metrics_snapshot().pages;

    let mut forged = Vec::new();
    for (key, value) in [
        ("subject", json!("8")),
        ("auth_session", json!("_00000000000000000000000000000000")),
        ("tenant", json!("other")),
        ("auth_session", Value::Null),
        ("guard", json!("admin")),
    ] {
        let mut viewer = genuine.clone();
        viewer[key] = value;
        forged.push(viewer);
    }
    for viewer in forged {
        let reply = render(&inbound, viewer.clone()).await;
        let status = reply["Inline"]["http_status"].as_u64();
        assert!(matches!(status, Some(401 | 403)), "{viewer} -> {reply}");
        assert_eq!(
            runtime.metrics_snapshot().pages,
            pages,
            "{viewer} mounted a page"
        );
    }

    let anonymous = render(&inbound, json!({})).await;
    assert_eq!(anonymous["Inline"]["http_status"], 200, "{anonymous}");
    running.shutdown().await.expect("shutdown");
}
