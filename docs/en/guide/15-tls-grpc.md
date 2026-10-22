# TLS, HTTP/2 and gRPC

This page turns on HTTP/2 for the public HTTP port, explains the configuration of in-process TLS, and shows the four steps that mount a gRPC service on the same port.

## Write the code

Create `Cargo.toml` with the `grpc` feature, which implies `http2` and provides `kxed::grpc::ctx` and `kxed::grpc::status`:

```toml
[package]
name = "guide-tls-grpc"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["grpc"] }
```

`src/main.rs`:

```rust
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

HTTP/2 applies only to the public HTTP port and is turned on by `server.http.h2.enabled`. Under TLS it is negotiated through ALPN; over cleartext it also needs `server.http.h2.h2c = true` and supports only clients that send the HTTP/2 preface directly (prior knowledge), not `Upgrade: h2c`. HTTP/1 clients keep working, and WebSocket still upgrades over HTTP/1. An application that needs HTTP/2 without gRPC enables the `http2` feature alone.

## Verification

Start with cleartext h2c on:

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

Request the index page with the HTTP/2 preface directly, then once more over HTTP/1:

```bash exec
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/
```

Expected output:

```text output
2
chat backend
```

## In-process TLS

In-process TLS enables the facade feature `tls` (aws-lc-rs) or `tls-ring` (ring) and sets `server.tls.enabled`, `server.tls.cert_path` and `server.tls.key_path`. To change certificates, overwrite those two files; the process loads them by itself and new connections use the new certificate. Hot reload and which ports it covers are in [SPEC's TLS and HTTP/2](../../SPEC.md#tlshttp2-与-http-层可选能力).

Add `tls` to `features` first, then try it once with a self-signed certificate:

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/chat-tls.key -out /tmp/chat-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/chat-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/chat-tls.key \
KXED__SERVER__HTTP__H2__ENABLED=true \
  cargo run
```

With the process running in the foreground, open another terminal:

```bash
curl --cacert /tmp/chat-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

Terminating TLS at a reverse proxy or load balancer works as well, see [`deploy/`](../../../deploy/README.md).

## Client IP

Audit logs, sign-in records and IP-based business checks need the address of the client that sent the request. Take a `ClientIp` handler parameter (it is in the prelude) and do not read `X-Forwarded-For` yourself. With a `ctx` at hand you can also call `ctx.client_ip()`, which returns `Option<IpAddr>`: inside an HTTP request it is the same address as `ClientIp`, on a WebSocket connection it is the address of the handshake request (the same as `ws.client_ip()`), and Task, Cron and business TCP/UDP have no HTTP request, so they get `None`:

<!-- not compiled: a fragment; the complete sign-in rate limit is in the Security README -->
```rust,ignore
async fn sign_in(client: ClientIp, ctx: AppCtx) -> Result<StatusCode, AppErr> {
    tracing::info!(%client, "sign-in attempt");
    ctx.rate_limiter()?.check(&SIGN_IN_QUOTA, &client.bucket().to_string()).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

Key per-source counts on `client.bucket()`, not on the raw address inside `ClientIp`: it groups IPv6 by /64, the same rule Security rate limits use, so an attacker gets no fresh quota by changing the address suffix; the reason is in [SECURITY.md](../../../SECURITY.md#http-与-websocket-默认防线).

When clients connect to the application directly, this is the connection peer. Behind a reverse proxy, register `SecurityPlugin`, declare that the forwarded headers the proxies write are trusted, and list the networks of every proxy hop:

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

The framework walks `X-Forwarded-For` from the rightmost entry to the left, skipping addresses in these networks, and the first address outside them is the client; spoofed entries the client writes on the left are never read. Of the three forwarded headers only the first present one is read, in the order `X-Forwarded-For`, `Forwarded`, `X-Real-IP`: without `X-Forwarded-For` the `for=` values of `Forwarded` follow the same rule, and only when both are absent is `X-Real-IP` taken; a value inside these networks is a proxy's own address and counts as no source (503). A request whose connection peer is not in `cidrs` has its forwarded headers ignored and counts as the peer. With `cidrs` empty, only one proxy hop is trusted and the rightmost entry is taken.

The edge proxy must overwrite or remove the forwarded headers it does not generate; for example a proxy that only writes `Forwarded` must drop any `X-Forwarded-For` the client sent. `cidrs` only decides which hops of a multi-hop chain are skipped and does not stop a spoofed header the edge proxy passes through. The rules and the deployment requirements for several proxy hops are in [SECURITY.md](../../../SECURITY.md).

`security.trusted_proxy` is the only proxy configuration to write. Security rate limits, the source count of failed Fly sign-ins, Livecell forward admission and the per-source WebSocket connection quota all read the same `ClientIp`; the deployment steps for a Fly admin are in [Deploying behind a reverse proxy in the Fly tutorial](../../FLY-GUIDE.md#部署到反向代理之后). The per-source connection quota of SSE, streaming gRPC and business TCP is decided before Security runs and still counts the connection peer, so behind a proxy add the proxy networks to `server.connections.exempt_sources`.

## gRPC

gRPC services are mounted on the same public HTTP port and share admission, connection slots and shutdown with the business routes, provided HTTP/2 is on: cleartext deployments set `server.http.h2.enabled` and `server.http.h2.h2c`, and TLS deployments enable `tls` as in the previous section. The compilable, tested project is the [grpc example](../../../examples/grpc/README.md); the four steps to wire it up follow.

Step one, dependencies and code generation. The kxed dependency enables the facade feature `grpc`. The example's build script compiles the `.proto` with the pure-Rust protox and hands it to `tonic_prost_build::compile_fds` to generate the messages, server and client, so the build needs no local protoc; the dependencies are `tonic` 0.14 (with `codegen`), `tonic-prost` and `prost` 0.14, and the build dependencies are `protox` and `tonic-prost-build`.

Step two, wrap the generated server in `kxed::grpc::GrpcRoutes` and mount it with `App::axum_router`:

<!-- not compiled: GreeterServer and GreeterService are generated from and defined by the grpc example -->
```rust,ignore
let app = App::new().axum_router(kxed::grpc::GrpcRoutes::new(GreeterServer::new(GreeterService)));
```

`GrpcRoutes` is written like tonic's `Routes`, with `add_service` for each further service; it records each service's name, so `./app routes` lists one row `/<package.Service>/*` of kind `grpc` per service. An unregistered service answers HTTP 404, which a tonic client receives as `UNIMPLEMENTED`.

Step three, get the `AppCtx` in a service method with `kxed::grpc::ctx(&request)?`. The generated trait methods only receive a `tonic::Request<T>` and have no axum extractors; its error is already a `tonic::Status`, so just use `?`:

<!-- not compiled: the method signature comes from the trait tonic generates -->
```rust,ignore
use kxed::grpc::status;

async fn archive(&self, request: Request<ArchiveRequest>) -> Result<Response<ArchiveReply>, Status> {
    let ctx = kxed::grpc::ctx(&request)?;
    let name = request.into_inner().name;
    let handle = ctx.submit(ArchiveGreeting { name }).await.map_err(status)?;
    Ok(Response::new(ArchiveReply { task_id: handle.id().to_string() }))
}
```

The `AppCtx` obtained this way is the same as an HTTP handler's: it carries the request id and identity of this request, reads state from `App::provide` and plugins, and can submit Tasks, publish Events, call Residents and push. The service struct does not hold an `AppCtx`: state is ready only after startup, and the identity differs on every request.

Step four, turn errors into gRPC statuses. `?` cannot turn `AppErr` or `TaskSubmitError` into `tonic::Status` directly, so write `.map_err(kxed::grpc::status)?`: `status` takes any error convertible to `AppErr`, the message is the same as the HTTP response, the code goes into the metadata `kxed-error`, and `Retry-After` into `retry-after` (1 for a 503 without explicit backoff).

`with_detail` fields go into `kxed-<key>` (underscores become hyphens, for example `kxed-task-id`), and field errors go into `kxed-fields` as JSON; values that are not visible ASCII become binary metadata under the same name plus `-bin`. The gRPC code is decided first by the `CallFailure` class and then by the HTTP status:

| `AppErr` | gRPC code | What the client does |
|---|---|---|
| Class `NotExecuted` (503, for example `task_storage_unavailable`, `authentication_unavailable`) | `UNAVAILABLE` | Certainly not executed; back off by `retry-after` and resend as is |
| Class `Indeterminate` (502, 504, for example `task_commit_unknown` with an unknown submission result; a 500 with no recorded class lands here too, including `AppErr::internal` and io errors) | `UNKNOWN` | May have executed; query by `kxed-task-id` or `kxed-schedule-id` first instead of resubmitting; `DEADLINE_EXCEEDED` is not used because clients often resend it like a timeout |
| 400, 422 | `INVALID_ARGUMENT` | Fix the request |
| 401, 403 | `UNAUTHENTICATED`, `PERMISSION_DENIED` | Sign in again or switch identity |
| 404 | `NOT_FOUND` | |
| 409 | `ABORTED` | Tell a duplicate submission from a state conflict by `kxed-error` |
| 412 | `FAILED_PRECONDITION` | |
| 413, 429 | `RESOURCE_EXHAUSTED` | Back off by `retry-after` on 429 |
| 408, a 504 with a settled outcome | `DEADLINE_EXCEEDED` | |
| 501 | `UNIMPLEMENTED` | |
| Other 4xx | `FAILED_PRECONDITION` | |
| Other 5xx that recorded the `Settled` class (for example `dispatch_encode_failed`) | `INTERNAL` | A resend gives the same result; fix the code or data according to `kxed-error` |

The message of `AppErr::internal` and io errors is fixed to `internal error`; the original text is written only to the server log.

By default `server.http.grpc.streaming = false`: the whole request body is at most `server.http.grpc.max_message_bytes` and `handler_timeout` applies, which suits unary calls and short server streams. In this mode an oversized request is rejected before the handler with HTTP 413 and no `grpc-status`, outside the table above: tonic clients see `INTERNAL` or `UNKNOWN` with `413` in the message. It certainly did not execute, so it can be resent after shrinking the request; do not query as the `UNKNOWN` row says.

Client streams, bidirectional streams and long server streams set `server.http.grpc.streaming = true`, which drops `handler_timeout`, checks the per-message limit frame by frame and answers an oversized message with `RESOURCE_EXHAUSTED`; the full rules are in the gRPC row of [SPEC section 1.1](../../SPEC.md#11-能力边界).

## Reference

- [SPEC section 5.1](../../SPEC.md#51-http): the HTTP/2 and TLS contract
- [grpc example](../../../examples/grpc/README.md): a gRPC service generated from `.proto` sharing the HTTP port
- [`deploy/`](../../../deploy/README.md): terminating TLS at a reverse proxy
