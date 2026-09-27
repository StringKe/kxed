//! 同一次 `#[dispatch]` 调用在本机执行与远端执行必须得到相同结果：操作者、帧上限、
//! 编码失败与解码失败都不能随选路变化。

use super::dispatch::{
    dispatch_runtime, dispatch_runtime_with_capability, wait_for_dispatch_mesh,
    StructuredDispatchError,
};
use super::*;
use kxed_core::audit::{as_actor, current_actor, Actor};
use std::collections::BTreeMap;

/// flatten 让 serde 以未知长度的 map 序列化，postcard 无法编码它。
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Flattened {
    #[serde(flatten)]
    extra: BTreeMap<String, u32>,
}

fn flattened() -> Flattened {
    Flattened {
        extra: BTreeMap::from([("a".to_owned(), 1)]),
    }
}

#[dispatch]
async fn caller_actor() -> std::result::Result<(String, Option<String>), StructuredDispatchError> {
    let actor = current_actor();
    Ok((actor.actor_type().to_owned(), actor.id().map(str::to_owned)))
}

#[dispatch]
async fn sized_argument(payload: Vec<u8>) -> std::result::Result<usize, StructuredDispatchError> {
    Ok(payload.len())
}

#[dispatch]
async fn sized_reply(len: usize) -> std::result::Result<Vec<u8>, StructuredDispatchError> {
    Ok(vec![0; len])
}

#[dispatch]
async fn flattened_argument(
    value: Flattened,
) -> std::result::Result<usize, StructuredDispatchError> {
    Ok(value.extra.len())
}

#[dispatch]
async fn flattened_reply() -> std::result::Result<Flattened, StructuredDispatchError> {
    Ok(flattened())
}

#[dispatch]
async fn json_reply() -> std::result::Result<serde_json::Value, StructuredDispatchError> {
    Ok(serde_json::json!({ "a": 1 }))
}

#[dispatch]
async fn json_argument(
    value: serde_json::Value,
) -> std::result::Result<bool, StructuredDispatchError> {
    Ok(value.is_object())
}

/// 长度前缀 3 字节加正文恰好等于帧上限：参数本身可编码，放进信封后才超限。
fn argument_filling_frame() -> Vec<u8> {
    vec![0; kxed_fabric::MAX_PAYLOAD - 3]
}

fn transport(status: StatusCode, message: &str) -> String {
    format!(
        "{:?}",
        Err::<(), _>(StructuredDispatchError::Transport {
            status: status.as_u16(),
            message: message.to_owned(),
        })
    )
}

fn expected() -> Vec<String> {
    let too_large = transport(
        StatusCode::PAYLOAD_TOO_LARGE,
        "dispatch payload is too large",
    );
    vec![
        format!(
            "{:?}",
            Ok::<_, ()>(("admin".to_owned(), Some("42".to_owned())))
        ),
        format!("{:?}", Ok::<_, ()>(("system".to_owned(), None::<String>))),
        too_large.clone(),
        too_large.clone(),
        too_large,
        transport(
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch argument encode",
        ),
        transport(StatusCode::INTERNAL_SERVER_ERROR, "dispatch reply encode"),
        transport(StatusCode::INTERNAL_SERVER_ERROR, "dispatch decode"),
        transport(StatusCode::INTERNAL_SERVER_ERROR, "decode"),
        format!("{:?}", Ok::<_, ()>(1usize)),
    ]
}

async fn observe() -> Vec<String> {
    let admin = Actor::new("admin", "42").expect("actor");
    let over_frame = kxed_fabric::MAX_PAYLOAD + 1;
    vec![
        format!("{:?}", as_actor(admin, caller_actor()).await),
        format!("{:?}", caller_actor().await),
        format!("{:?}", sized_argument(vec![0; over_frame]).await),
        format!("{:?}", sized_argument(argument_filling_frame()).await),
        format!(
            "{:?}",
            sized_reply(over_frame).await.map(|reply| reply.len())
        ),
        format!("{:?}", flattened_argument(flattened()).await),
        format!("{:?}", flattened_reply().await),
        format!("{:?}", json_reply().await),
        format!("{:?}", json_argument(serde_json::json!({ "a": 1 })).await),
        format!("{:?}", sized_argument(vec![7]).await),
    ]
}

#[tokio::test]
async fn the_dispatch_envelope_keeps_its_wire_bytes() {
    let actor = Actor::new("user", "7").expect("actor");
    let frame = as_actor(actor, async {
        crate::dispatch_request_bytes("id", 3, Bytes::from_static(b"p")).expect("envelope")
    })
    .await;
    assert_eq!(
        frame.as_ref(),
        [2, b'i', b'd', 3, 1, b'p', 1, 4, b'u', b's', b'e', b'r', 1, 1, b'7']
    );
    let decoded = crate::postcard_from::<crate::DispatchRequest>(&frame).expect("decode");
    assert_eq!(
        (
            decoded.identity.as_str(),
            decoded.version,
            decoded.payload.as_ref()
        ),
        ("id", 3, b"p".as_slice())
    );
    let actor = decoded.actor.expect("actor");
    assert_eq!((actor.actor_type(), actor.id()), ("user", Some("7")));
    let system = crate::dispatch_request_bytes("id", 3, Bytes::new()).expect("envelope");
    assert!(system.ends_with(&[1, 6, b's', b'y', b's', b't', b'e', b'm', 0]));
    let decoded = crate::postcard_from::<crate::DispatchRequest>(&system).expect("decode");
    let actor = decoded.actor.expect("actor");
    assert_eq!((actor.actor_type(), actor.id()), ("system", None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_and_remote_dispatch_share_actor_frame_limit_and_codec_outcomes() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let local = dispatch_runtime(910, None).await;
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&local);
    let local_outcomes = observe().await;
    local.shutdown().await.expect("local shutdown");

    let remote = dispatch_runtime(920, None).await;
    let seed = remote
        .fabric
        .gossip_advertise()
        .expect("remote gossip address")
        .to_string();
    let caller = dispatch_runtime_with_capability(930, Some(seed), false).await;
    wait_for_dispatch_mesh(&caller, &remote).await;
    *ACTIVE_RUNTIME.write() = Arc::downgrade(&caller);
    let remote_outcomes = observe().await;
    caller.shutdown().await.expect("caller shutdown");
    remote.shutdown().await.expect("remote shutdown");

    assert_eq!((local_outcomes, remote_outcomes), (expected(), expected()));
}
