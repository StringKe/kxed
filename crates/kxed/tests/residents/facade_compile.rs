use kxed::http::Router;
use kxed::net::{Tcp, TcpService, Udp, UdpService, Uid, Ws};
use kxed::prelude::*;
use kxed::resident::{ResidentCallError, ResidentError, ResidentRef};

#[event]
struct Notice {
    value: u32,
}

#[event]
struct UserNotice {
    uid: Uid,
}

#[event]
#[derive(kxed::serde::Deserialize, kxed::serde::Serialize)]
#[serde(crate = "kxed::serde")]
struct ExplicitSerdeNotice {
    value: u32,
}

#[derive(Serialize, Deserialize)]
struct Work {
    value: u32,
}

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Work {
    async fn run(self, ctx: &TaskCtx) -> std::result::Result<(), AppErr> {
        ctx.push("compile-user", Notice { value: self.value })
            .await?;
        Ok(())
    }
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct CompileRoomCall;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct CompileRoomReply;

struct CompileRoom;

#[kxed::resident(
    name = "kxed.tests.compile_room",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m",
)]
impl Resident for CompileRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(CompileRoom)
    }
}

#[handles]
impl Handles<CompileRoomCall> for CompileRoom {
    type Reply = CompileRoomReply;

    async fn handle(
        &mut self,
        _call: CompileRoomCall,
        _ctx: &ResidentCtx,
    ) -> Result<CompileRoomReply, String> {
        Ok(CompileRoomReply)
    }
}

/// `ResidentCallError<E>` 从 `kxed::resident` 引入后按变体 match；它是 `#[non_exhaustive]`，crate 外必须带通配臂。
fn describe_resident_call_error(error: ResidentCallError<String>) -> &'static str {
    match error {
        ResidentCallError::Business(_) => "business",
        ResidentCallError::Activate(_) => "activate",
        ResidentCallError::Unavailable => "unavailable",
        ResidentCallError::Busy => "busy",
        ResidentCallError::Superseded => "superseded",
        ResidentCallError::Timeout => "timeout",
        ResidentCallError::Interrupted => "interrupted",
        ResidentCallError::TooLarge => "too_large",
        ResidentCallError::Codec => "codec",
        ResidentCallError::ReplyUndeliverable => "reply_undeliverable",
        ResidentCallError::NotRegistered => "not_registered",
        ResidentCallError::Closed => "closed",
        ResidentCallError::Panic => "panic",
        ResidentCallError::InvalidId(_) => "invalid_id",
        _ => "other",
    }
}

#[dispatch]
async fn calculate(_ctx: &kxed::AppCtx, value: u32) -> Result<u32, AppErr> {
    Ok(value + 1)
}

#[on(Notice)]
async fn observe(_event: Notice) {}

async fn index(ctx: AppCtx) -> Result<Json<&'static str>, AppErr> {
    ctx.broadcast("compile", Notice { value: 1 }).await?;
    Ok(Json("ok"))
}

async fn socket(mut socket: Ws) -> Result<(), AppErr> {
    socket.bind("compile-user")?;
    socket.join("compile")?;
    socket.send(Notice { value: 1 })?;
    socket.send_bytes(Bytes::new())?;
    if socket.recv().await?.is_some() {
        socket.broadcast("compile", Notice { value: 2 }).await?;
    }
    socket.leave("compile")?;
    socket.unbind()?;
    socket.close()?;
    Ok(())
}

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.bind("compile-user")?;
    socket.join("compile")?;
    socket.send(Notice { value: 1 })?;
    socket.send_bytes(Bytes::new())?;
    if socket.recv().await?.is_some() {
        socket.push("compile-user", Notice { value: 2 }).await?;
    }
    socket.leave("compile")?;
    socket.unbind()?;
    socket.close()?;
    Ok(())
}

async fn udp(packet: Udp) -> Result<(), AppErr> {
    packet.reply(Notice { value: 1 })?;
    packet.reply_bytes(packet.bytes().clone())?;
    packet.bind("compile-user")?;
    Ok(())
}

fn routes(router: &mut Router) {
    router.get("/", index);
    router.post("/", index);
    router.ws("/ws", socket);
}

#[test]
fn design_facade_is_constructible() {
    kxed::metrics::counter!("kxed_facade_compile_total").increment(1);
    let _app = App::new()
        .config(crate::support::ephemeral())
        .routes(routes)
        .tcp(
            "lines",
            TcpService::new(tcp).with_codec(kxed::net::codec::BytesCodec::new),
        )
        .udp("main", UdpService::new(udp));

    fn main_result_shape() -> kxed::Result<()> {
        Ok(())
    }
    main_result_shape().unwrap();
}

/// `ctx.resident` 不会失败：AppState 里没有 `ResidentService` 时，引用在调用时返回 `Closed`。
#[tokio::test]
async fn a_resident_reference_without_the_service_reports_closed_at_call_time() {
    let ctx = AppCtx::new(kxed::plugin::AppState::default());
    let reference: ResidentRef<CompileRoom> = ctx.resident("compile-room");
    assert!(matches!(
        reference.is_owned_local(),
        Err(ResidentError::Closed)
    ));
    assert!(matches!(
        reference.call(CompileRoomCall).await,
        Err(ResidentCallError::Closed)
    ));
    assert_eq!(
        describe_resident_call_error(ResidentCallError::Unavailable),
        "unavailable"
    );
}

#[test]
fn secret_values_can_be_exposed_through_the_facade() {
    use kxed::config::{ExposeSecret, SecretString};
    let secret = SecretString::from("facade-token");
    assert_eq!(secret.expose_secret(), "facade-token");
}

#[test]
fn http_router_composition_round_trips() {
    #[derive(Clone)]
    struct NativeState;

    async fn fallback() -> &'static str {
        "fallback"
    }

    use kxed_core::http::extract::State;

    async fn state(State(_state): State<NativeState>) -> &'static str {
        "state"
    }

    use kxed::http::middleware::{Next, from_fn};

    let native: kxed::http::CoreRouter = kxed::http::CoreRouter::new()
        .route("/native", kxed_core::http::get(|| async { "native" }))
        .route("/state", kxed_core::http::get(state))
        .fallback(fallback)
        .with_state(NativeState);
    let mut router = Router::from_http(native);
    router.nest_http(
        "/nested",
        kxed::http::CoreRouter::new().route("/", kxed_core::http::get(|| async { "nested" })),
    );
    router.map_http(|router| {
        router
            .merge(
                kxed::http::CoreRouter::new()
                    .route("/merged", kxed_core::http::get(|| async { "merged" })),
            )
            .layer(from_fn(|req: kxed::http::Request, next: Next| async move {
                next.run(req).await
            }))
    });
    let native = router.into_http().expect("no WebSocket routes");
    let _app = App::new().http_router(native);

    let mut facade_paths = Router::new();
    facade_paths
        .route("/delete", delete(|| async {}))
        .route("/head", head(|| async {}))
        .route("/options", options(|| async {}))
        .route("/patch", patch(|| async {}))
        .route("/put", put(|| async {}));
    let _native_paths = kxed::http::CoreRouter::<()>::new()
        .route("/put", put(|| async {}).into_core())
        .route("/trace", kxed_core::http::trace(|| async {}));

    let mut shorthand = Router::new();
    shorthand
        .get("/notes/{id}", || async {})
        .post("/notes", || async {})
        .put("/notes/{id}", || async {})
        .patch("/notes/{id}", || async {})
        .delete("/notes/{id}", || async {});
    let _ = App::new().http_router(shorthand.into_http().expect("no WebSocket routes"));
}
