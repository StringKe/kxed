use kxed::prelude::*;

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

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 4100
)]
struct Work {
    value: u32,
}

impl NormalTask for Work {
    fn run(self, _: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move {
            JobCtx::current()
                .push(
                    Uid(Bytes::from_static(b"compile-user")),
                    Notice { value: self.value },
                )
                .map_err(|reject| format!("{reject:?}"))
        })
    }
}

#[dispatch]
async fn calculate(value: u32) -> Result<u32, AppErr> {
    Ok(value + 1)
}

#[on(Notice)]
async fn observe(_event: Notice) {}

async fn index(ctx: AppCtx) -> Result<Json<&'static str>, AppErr> {
    ctx.broadcast("compile", Notice { value: 1 })?;
    Ok(Json("ok"))
}

async fn socket(mut socket: Ws, ctx: ConnCtx) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(b"compile-user")))?;
    socket.join("compile")?;
    socket.send(Notice { value: 1 })?;
    socket.send_bytes(Bytes::new())?;
    if socket.recv().await?.is_some() {
        ctx.broadcast("compile", Notice { value: 2 })?;
    }
    socket.leave("compile")?;
    socket.unbind()?;
    socket.close()?;
    Ok(())
}

async fn tcp(mut socket: Tcp, ctx: ConnCtx) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(b"compile-user")))?;
    socket.join("compile")?;
    socket.send(Notice { value: 1 })?;
    socket.send_bytes(Bytes::new())?;
    if socket.recv().await?.is_some() {
        ctx.push(
            Uid(Bytes::from_static(b"compile-user")),
            Notice { value: 2 },
        )?;
    }
    socket.leave("compile")?;
    socket.unbind()?;
    socket.close()?;
    Ok(())
}

struct NewlineFramer;

impl TcpFramer for NewlineFramer {
    fn max_frame_len(&self) -> usize {
        MAX_TCP_PAYLOAD + 1
    }

    fn decode(&self, source: &mut BytesMut) -> Result<Option<Bytes>, AppErr> {
        let Some(end) = source.iter().position(|byte| *byte == b'\n') else {
            return Ok(None);
        };
        let mut frame = source.split_to(end + 1);
        frame.truncate(end);
        Ok(Some(frame.freeze()))
    }

    fn encode(&self, payload: &[u8], destination: &mut BytesMut) -> Result<(), AppErr> {
        destination.extend_from_slice(payload);
        destination.extend_from_slice(b"\n");
        Ok(())
    }
}

async fn udp(packet: Datagram, ctx: UdpCtx) -> Result<(), AppErr> {
    ctx.reply(Notice { value: 1 })?;
    ctx.reply_bytes(packet.src, packet.bytes)?;
    ctx.bind_addr(packet.src, Uid(Bytes::from_static(b"compile-user")))?;
    Ok(())
}

fn routes(router: &mut Router) {
    router.get("/", index);
    router.post("/", index);
    router.ws("/ws", socket);
}

fn events(events: &mut Events) {
    events.register::<Notice>();
    events.register::<UserNotice>();
    events.register::<ExplicitSerdeNotice>();
}

#[test]
fn design_facade_is_constructible() {
    metrics::counter!("kxed_facade_compile_total").increment(1);
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let _app = App::new()
        .runtime_config(runtime)
        .routes(routes)
        .tcp_framer(NewlineFramer)
        .on_tcp(tcp)
        .on_udp(udp)
        .events(events);

    fn main_result_shape() -> kxed::Result<()> {
        Ok(())
    }
    main_result_shape().unwrap();
}

#[test]
fn secret_values_can_be_exposed_through_the_facade() {
    let secret = SecretString::from("facade-token");
    assert_eq!(secret.expose_secret(), "facade-token");
}

#[test]
fn axum_router_composition_round_trips() {
    #[derive(Clone)]
    struct NativeState;

    async fn fallback() -> &'static str {
        "fallback"
    }

    async fn state(State(_state): State<NativeState>) -> &'static str {
        "state"
    }

    let native: kxed::AxumRouter = kxed::AxumRouter::new()
        .route("/native", get(|| async { "native" }))
        .route("/state", get(state))
        .fallback(fallback)
        .with_state(NativeState);
    let mut router = Router::from_axum(native);
    router.map_axum(|router| {
        router
            .nest(
                "/nested",
                kxed::AxumRouter::new().route("/", get(|| async { "nested" })),
            )
            .merge(kxed::AxumRouter::new().route("/merged", get(|| async { "merged" })))
            .layer(kxed::tower_http::trace::TraceLayer::new_for_http())
    });
    let native = router.into_axum().expect("no WebSocket routes");
    let _app = App::new().axum_router(native);

    let _facade_paths = kxed::axum::Router::<()>::new()
        .route("/delete", delete(|| async {}))
        .route("/head", head(|| async {}))
        .route("/options", options(|| async {}))
        .route("/patch", patch(|| async {}))
        .route("/put", put(|| async {}))
        .route("/trace", trace(|| async {}));
}
