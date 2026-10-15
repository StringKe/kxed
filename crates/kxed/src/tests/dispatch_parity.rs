//! 同一次 `#[dispatch]` 调用在本机执行与远端执行必须得到相同结果：操作者、帧上限、
//! 编码失败与解码失败都不能随选路变化。

use super::dispatch::{
    caller_ctx, dispatch_runtime, dispatch_runtime_with_capability, wait_for_dispatch_mesh,
    StructuredDispatchError,
};
use super::*;
use kxed_core::audit::{current_actor, within_actor, Actor};

/// 编码器拒绝的值：两条路径都要在编码处失败，而不是把错误带到执行侧。
#[derive(Debug)]
struct Unencodable;

impl serde::Serialize for Unencodable {
    fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("unencodable"))
    }
}

impl<'de> serde::Deserialize<'de> for Unencodable {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> std::result::Result<Self, D::Error> {
        <u8 as serde::Deserialize>::deserialize(decoder).map(|_| Self)
    }
}

/// 能编码、解不开的值：解码失败在两条路径上都要落成同一个结局。
#[derive(Debug, serde::Serialize)]
struct Undecodable(u8);

impl<'de> serde::Deserialize<'de> for Undecodable {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> std::result::Result<Self, D::Error> {
        Err(serde::de::Error::custom("undecodable"))
    }
}

#[dispatch]
async fn caller_actor(
    _ctx: &AppCtx,
) -> std::result::Result<(String, Option<String>), StructuredDispatchError> {
    let actor = current_actor();
    Ok((actor.actor_type().to_owned(), actor.id().map(str::to_owned)))
}

#[dispatch]
async fn sized_argument(
    _ctx: &AppCtx,
    payload: Vec<u8>,
) -> std::result::Result<usize, StructuredDispatchError> {
    Ok(payload.len())
}

#[dispatch]
async fn sized_reply(
    _ctx: &AppCtx,
    len: usize,
) -> std::result::Result<Vec<u8>, StructuredDispatchError> {
    Ok(vec![0; len])
}

static OVERSIZED_ARGUMENT_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[dispatch]
async fn counted_argument(
    _ctx: &AppCtx,
    payload: Vec<u8>,
) -> std::result::Result<usize, StructuredDispatchError> {
    OVERSIZED_ARGUMENT_CALLS.fetch_add(1, Ordering::Relaxed);
    Ok(payload.len())
}

#[dispatch]
async fn unencodable_argument(
    _ctx: &AppCtx,
    _value: Unencodable,
) -> std::result::Result<usize, StructuredDispatchError> {
    Ok(1)
}

#[dispatch]
async fn unencodable_reply(
    _ctx: &AppCtx,
) -> std::result::Result<Unencodable, StructuredDispatchError> {
    Ok(Unencodable)
}

#[dispatch]
async fn undecodable_reply(
    _ctx: &AppCtx,
) -> std::result::Result<Undecodable, StructuredDispatchError> {
    Ok(Undecodable(1))
}

#[dispatch]
async fn undecodable_argument(
    _ctx: &AppCtx,
    value: Undecodable,
) -> std::result::Result<u8, StructuredDispatchError> {
    Ok(value.0)
}

/// 远端在执行进程 poll 时解码参数，本机也必须在 panic 收口范围内解码。
#[derive(Debug, serde::Serialize)]
struct PanicOnDecode(u8);

impl<'de> serde::Deserialize<'de> for PanicOnDecode {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> std::result::Result<Self, D::Error> {
        panic!("dispatch argument decode panic")
    }
}

/// 远端在执行进程编码应答，本机也必须在 panic 收口范围内编码。
#[derive(Debug)]
struct PanicOnEncode;

impl serde::Serialize for PanicOnEncode {
    fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
        panic!("dispatch reply encode panic")
    }
}

impl<'de> serde::Deserialize<'de> for PanicOnEncode {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> std::result::Result<Self, D::Error> {
        <u8 as serde::Deserialize>::deserialize(decoder).map(|_| Self)
    }
}

#[dispatch]
async fn panicking_handler(_ctx: &AppCtx) -> std::result::Result<u8, StructuredDispatchError> {
    panic!("dispatch handler panic")
}

#[dispatch]
async fn panicking_argument(
    _ctx: &AppCtx,
    value: PanicOnDecode,
) -> std::result::Result<u8, StructuredDispatchError> {
    Ok(value.0)
}

#[dispatch]
async fn panicking_reply(
    _ctx: &AppCtx,
) -> std::result::Result<PanicOnEncode, StructuredDispatchError> {
    Ok(PanicOnEncode)
}

/// CBOR 数组头 3 字节加每个 0 各 1 字节恰好等于帧上限：参数本身可编码，放进信封后才超限。
fn argument_filling_frame() -> Vec<u8> {
    vec![0; kxed_fabric::MAX_PAYLOAD - 3]
}

/// 帧恰好等于帧上限的 `sized_argument` 参数长度。帧依次是 8 字节键、名字、version 1、参数字节与操作者；
/// 参数字节的 postcard 长度前缀与其中 CBOR 数组头各占 3 字节，元素 0 各占 1 字节。
fn envelope_filling_len(actor_wire: usize) -> usize {
    let name = "sized_argument".len();
    let name_wire = name + if name < 128 { 1 } else { 2 };
    kxed_fabric::MAX_PAYLOAD - 8 - name_wire - 1 - 3 - 3 - actor_wire
}

/// 信封里 `Some(("system", None))` 与 `Some(("admin", Some("42")))` 的 postcard 长度。
const SYSTEM_WIRE: usize = 9;
const ADMIN_WIRE: usize = 11;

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
    let panicked = transport(
        StatusCode::INTERNAL_SERVER_ERROR,
        "dispatch handler panicked",
    );
    vec![
        format!(
            "{:?}",
            Ok::<_, ()>(("admin".to_owned(), Some("42".to_owned())))
        ),
        format!("{:?}", Ok::<_, ()>(("system".to_owned(), None::<String>))),
        too_large.clone(),
        too_large.clone(),
        transport(StatusCode::BAD_GATEWAY, "dispatch reply undeliverable"),
        too_large.clone(),
        "0".to_owned(),
        transport(
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch argument encode",
        ),
        transport(StatusCode::INTERNAL_SERVER_ERROR, "dispatch reply encode"),
        transport(StatusCode::BAD_GATEWAY, "dispatch reply undecodable"),
        transport(
            StatusCode::INTERNAL_SERVER_ERROR,
            "dispatch argument decode",
        ),
        format!("{:?}", Ok::<_, ()>(1usize)),
        format!("{:?}", Ok::<_, ()>(envelope_filling_len(SYSTEM_WIRE))),
        too_large.clone(),
        format!("{:?}", Ok::<_, ()>(envelope_filling_len(ADMIN_WIRE))),
        too_large,
        panicked.clone(),
        panicked.clone(),
        panicked,
        format!("{:?}", Ok::<_, ()>(4096usize)),
        format!("{:?}", (Ok::<_, ()>(300usize), Ok::<_, ()>(1usize))),
    ]
}

async fn observe(ctx: &AppCtx) -> Vec<String> {
    let admin = Actor::new("admin", "42").expect("actor");
    let over_frame = kxed_fabric::MAX_PAYLOAD + 1;
    let system_fill = envelope_filling_len(SYSTEM_WIRE);
    let admin_fill = envelope_filling_len(ADMIN_WIRE);
    vec![
        format!("{:?}", within_actor(admin.clone(), caller_actor(ctx)).await),
        format!("{:?}", caller_actor(ctx).await),
        format!("{:?}", sized_argument(ctx, vec![0; over_frame]).await),
        format!("{:?}", sized_argument(ctx, argument_filling_frame()).await),
        format!(
            "{:?}",
            sized_reply(ctx, over_frame).await.map(|reply| reply.len())
        ),
        format!("{:?}", counted_argument(ctx, vec![0; over_frame]).await),
        OVERSIZED_ARGUMENT_CALLS.load(Ordering::Relaxed).to_string(),
        format!("{:?}", unencodable_argument(ctx, Unencodable).await),
        format!("{:?}", unencodable_reply(ctx).await.map(|_| ())),
        format!("{:?}", undecodable_reply(ctx).await.map(|_| ())),
        format!("{:?}", undecodable_argument(ctx, Undecodable(1)).await),
        format!("{:?}", sized_argument(ctx, vec![7]).await),
        format!("{:?}", sized_argument(ctx, vec![0; system_fill]).await),
        format!("{:?}", sized_argument(ctx, vec![0; system_fill + 1]).await),
        format!(
            "{:?}",
            within_actor(admin.clone(), sized_argument(ctx, vec![0; admin_fill])).await
        ),
        format!(
            "{:?}",
            within_actor(admin, sized_argument(ctx, vec![0; admin_fill + 1])).await
        ),
        format!("{:?}", panicking_handler(ctx).await),
        format!("{:?}", panicking_argument(ctx, PanicOnDecode(1)).await),
        format!("{:?}", panicking_reply(ctx).await.map(|_| ())),
        format!(
            "{:?}",
            sized_reply(ctx, 4096).await.map(|reply| reply.len())
        ),
        format!(
            "{:?}",
            tokio::join!(
                sized_argument(ctx, vec![1; 300]),
                sized_argument(ctx, vec![2])
            )
        ),
    ]
}

#[tokio::test]
async fn the_dispatch_envelope_keeps_its_wire_bytes() {
    let actor = Actor::new("user", "7").expect("actor");
    let frame = within_actor(actor, async {
        crate::__private::dispatch_request_bytes(7, "id", 3, Bytes::from_static(b"p"))
            .expect("envelope")
    })
    .await;
    let (key, envelope) = frame.split_at(8);
    assert_eq!(key, 7_u64.to_le_bytes());
    assert_eq!(
        envelope,
        [2, b'i', b'd', 3, 1, b'p', 1, 4, b'u', b's', b'e', b'r', 1, 1, b'7']
    );
    let decoded =
        kxed_event::postcard_from::<crate::__private::DispatchRequest>(envelope).expect("decode");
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
    let system =
        crate::__private::dispatch_request_bytes(7, "id", 3, Bytes::new()).expect("envelope");
    assert!(system.ends_with(&[1, 6, b's', b'y', b's', b't', b'e', b'm', 0]));
    let decoded = kxed_event::postcard_from::<crate::__private::DispatchRequest>(&system[8..])
        .expect("decode");
    let actor = decoded.actor.expect("actor");
    assert_eq!((actor.actor_type(), actor.id()), ("system", None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_and_remote_dispatch_share_actor_frame_limit_and_codec_outcomes() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let local = dispatch_runtime(910, None).await;
    let ctx = caller_ctx(&local);
    let local_outcomes = observe(&ctx).await;
    drop(ctx);
    local.shutdown().await.expect("local shutdown");

    let remote = dispatch_runtime(920, None).await;
    let seed = remote
        .fabric
        .gossip_advertise()
        .expect("remote gossip address")
        .to_string();
    let caller = dispatch_runtime_with_capability(930, Some(seed), false).await;
    wait_for_dispatch_mesh(&caller.fabric, &remote.fabric).await;
    let ctx = caller_ctx(&caller);
    let remote_outcomes = observe(&ctx).await;
    drop(ctx);
    caller.shutdown().await.expect("caller shutdown");
    remote.shutdown().await.expect("remote shutdown");

    assert_eq!((local_outcomes, remote_outcomes), (expected(), expected()));
}
