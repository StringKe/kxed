# kxed

kxed is a Rust backend framework. HTTP, WebSocket, business TCP, business UDP, Task, Cron, Event and Resident live in one codebase and build into one binary.

One process and many processes use the same API. Instances share the execution resources named in configuration; the framework discovers members, distributes tasks and coordinates stateful entities. Ordinary network requests run on the process that accepted them, and adding instances does not turn handlers into node calls.

This page is the English translation of the [Chinese README](../../README.md). The other English pages are the [getting-started guide](GUIDE.md) and the [runtime model](MODEL.md); every other document is written in Simplified Chinese, with API names, commands and terms kept in English.

## Quick start

The repository uses Rust `1.98.1`. An application can take the default assembly through the `kxed` facade, or depend on the capability and plugin crates directly. kxed is not published on crates.io, so applications depend on the git repository. The default assembly needs no patch table; enabling a PostgreSQL or MySQL feature also requires copying the `[patch.crates-io]` table from [Dependency patches](#dependency-patches):

```toml
[package]
name = "my-backend"
version = "0.1.0"
edition = "2021"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`edition` is 2021: the kxed repository, every example and the guide's verification project are edition 2021; `cargo xtask readme-consumer --edition 2024` switches this section's project to edition 2024 but has no run record yet, and there is likewise no verification record that kxed's attribute macros compile when expanded in an edition 2024 application; see [Known issues](../KNOWN-ISSUES.md#缺少验证证据).

`Cargo.lock` records the commit that was resolved, and later builds stay on it. To pin a specific commit, add the same `rev = "<commit>"` to every git dependency and patch entry that points at this repository. Before a release, `cargo xtask readme-consumer` builds a project outside the repository from these two code blocks verbatim and runs it against the pushed commit.

Register an HTTP route in `src/main.rs`:

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
```

The first run generates the application's own `Cargo.lock`; later builds keep and use it:

```bash
cargo generate-lockfile
cargo run --locked
```

Open `http://127.0.0.1:8080/` from another terminal.

The same example runs inside the repository:

```bash
cargo run --locked -p kxed-example-hello
```

To continue with WebSocket, background tasks and stateful entities, see the [getting-started guide](GUIDE.md). Before deploying, check these items:

- Operations endpoints: `/healthz`, `/readyz` and `/metrics` are reserved by the framework. When HTTP binds a non-loopback address they answer only on `server.management.bind`, and the process must also register SecurityPlugin and declare `security.trusted_proxy.policy`, see [SECURITY.md](../../SECURITY.md).
- Logs: before startup, `run()` writes logs to stdout according to `RUST_LOG` (default `info`) and `KXED_LOG_FORMAT` (`text` or `json`). The facade re-exports `kxed::tracing`, so `kxed::tracing::info!` needs no separate tracing dependency.
- Configuration check: run the binary with `KXED_CONFIG_CHECK=1`. It only validates configuration without starting, and exits 0 on success or 78 on failure. Pass configuration read before `run()` through `App::exit_on_config_error`: only then does a check failure exit 78 with a report, while a plain `?` exits 1.
- Blocking IO: applications whose handlers use `tokio::task::spawn_blocking` or `tokio::fs`, and applications that enable the `static-files` or `tls` feature (static file mounts and certificate reload also read files on the Tokio blocking pool), should make `main` a synchronous function and call `App::new()...run_blocking()`. A blocking task stuck on a slow disk keeps the runtime of `#[kxed::tokio::main]` waiting after shutdown, while `run_blocking` exits after at most 10 more seconds.
- Panic isolation: the application profile must not set `panic = "abort"`, because isolating handler panics relies on unwinding.

## Features

| Capability | Purpose | Details |
| --- | --- | --- |
| HTTP, WebSocket, TCP, UDP | Network requests and long-lived connections on axum, Tokio and tokio-util codecs; business TCP and UDP are named listeners, and SSE and streaming gRPC finish cleanly at shutdown; see [examples/grpc](../../examples/grpc/README.md) for gRPC | [Public protocol](../SPEC.md#5-http-和-websocket) |
| Task, Cron, Map, MapReduce | Immediate, delayed, periodic and sharded tasks with durable state, retries, dead letters, cancellation and recovery; SQL storage can commit inside a business transaction (outbox) | [Task](../../capabilities/task/README.md) |
| Result dispatch | Run a typed function on an executing process and return its result | [Runtime model](MODEL.md), [example](../../examples/result-dispatch/README.md) |
| Event, Presence | Process subscriptions, durable at-least-once subscriptions through persistent Tasks, connection lookup, user push and topic broadcast | [capabilities](../../capabilities/README.md) |
| Resident | Stateful entities located by business ID and executed serially | [Resident](../RESIDENT.md) |
| Livecell | UI defined in Rust; the browser sends events back and updates the HTML; built-in en and zh-CN strings | [runtime](../../plugins/livecell/engine/README.md) |
| SDUI | Fields, tables, standard and cursor pagination, layout and action components | [Base components](../../plugins/livecell/sdui/README.md) |
| Fly | The standalone `kxed-livecell-fly` crate combining Resource, CRUD, relations, actions and accounts | [Application layer](../../plugins/livecell/fly/README.md) |
| Plugin | Lifecycle, configuration, resource management and the HTTP pipeline | [Plugin guide](../PLUGIN.md) |

Official integrations include Security, Session, Auth, Authz, Cache, Redis, SeaORM, Search, Object Store, Templates and I18n (localized messages for plain HTTP handlers). Optional features are off by default; once selected, the application registers the plugins it needs. Feature names and configuration entry points are listed in [Official plugins](../../plugins/README.md). Features go on the git dependency from the quick start; selecting a PostgreSQL or MySQL feature adds the patch table from [Dependency patches](#dependency-patches):

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["security", "auth", "authz", "session", "livecell-fly"] }
```

## Out of scope

| Item | Notes |
| --- | --- |
| crates.io releases and version tags | Applications use the git dependency above, plus the patch table for PostgreSQL and MySQL features |
| Email and OIDC | Authentication is username, password and optional TOTP only; there is no password reset, email verification or email MFA |
| Windows | Not supported, see Platform support below |
| Hosted CI | The repository ships no GitHub Actions workflow or dependabot configuration; gates and scheduled verification run locally through `cargo xtask gate` and `cargo xtask verify-all` |
| Event history and offline catch-up, more than 32 live processes | Trade-offs in [SPEC section 1.1](../SPEC.md#11-能力边界) |

## Multiple processes and data

The default configuration uses loopback and suits a single process run directly. A multi-instance deployment configures reachable private addresses and seeds, and runs the same binary. Membership and routing belong to the internal Fabric, and business handlers never receive node identities. Once a Fabric endpoint leaves loopback, `fabric.psk` is required; traffic between nodes is encrypted after a Noise handshake, and the cluster ports should still stay on a private network, see [Fabric transport](../FABRIC-TRANSPORT.md#安全与可观测性).

The default Task assembly persists tasks, Cron and graph execution state. The data source comes from `tasks.storage` or `App::task_store`, and instances sharing the database and namespace split the work automatically. The framework never switches databases by process count; business side effects are made idempotent by handlers using business keys. Configuration is in the [configuration reference](../CONFIGURATION.md), recovery semantics in the [Task storage protocol](../../capabilities/task/STORAGE.md).

Going from one process to several processes across hosts also means replacing in-process data, not only setting Fabric addresses. The in-process implementations of Task storage, Session, Cache, rate limiting, authentication records, Search and object storage keep one copy per process in a cluster, and a process configured with `fabric.seeds` refuses to start unless `fabric.allow_process_local` lists them; the criteria and consequences of each item are in the [scaling guide](../SCALING.md#进程内数据的判定):

| Data | Requirement across hosts |
|---|---|
| Task storage | Shared PostgreSQL, MySQL, TiDB, Redis or Valkey, built with the `task-postgres`, `task-mysql` or `task-redis` feature |
| Session, Cache and rate limiting | Register `RedisPlugin` and set `redis.url`; the default `auto` of `session.backend`, `cache.backend` and `security.rate_limit.backend` then selects Redis (feature `cluster-backends` compiles them in at once); sessions can also live in a shared database through `SqlSessionStore` |
| Authentication records | `SqlAuthStore` on shared PostgreSQL, MySQL or TiDB |
| Search | Set `search.engine` to `database` or an external engine, not `memory` |
| Object storage | `ObjectStorePlugin::new()` with `object_store.s3.*`, not `ObjectStorePlugin::memory()` |
| Livecell uploads | `UploadHandler` writes to storage readable by the whole cluster; S3-compatible storage is available through feature `livecell-object-store`; the deployment checklist is in [Livecell with multiple processes](../../deploy/README.md#livecell-多进程) |
| Resident and explicit in-memory Cron | The placement plane holds at most 32 live processes; beyond that these two refuse new activations while the other protocol surfaces keep serving, see [SPEC section 10.2](../SPEC.md#102-n1) |

A Livecell page stays on its owner process, and other ingress instances forward to it transparently. When the owner exits, the page is remounted from the fields the browser is allowed to restore. Rust private memory and uploads in progress are not restored. Uploads with multiple instances need shared storage, see the [Livecell contract](../LIVECELL.md).

Every delivery and every shutdown wait is bounded in capacity or time. The exact guarantees are in the [product specification](../SPEC.md), and the security assumptions in [SECURITY.md](../../SECURITY.md).

## Dependency patches

The `chitchat` (Fabric gossip), `fred` (Redis client) and `sqlx-core` (SQL driver) crates that kxed depends on carry patches from the in-repository [`third_party/`](../../third_party/README.md). The `chitchat` and `fred` copies are renamed to `kxed-chitchat` and `kxed-fred` and resolve as path dependencies together with kxed; `sqlx-core` is a transitive dependency of sea-orm and can only be replaced through `[patch.crates-io]`:

| crate | What the patch fixes | Without the patch |
|---|---|---|
| `chitchat` 0.13.0 | A gossip key starting with a multi-byte UTF-8 character no longer panics out of bounds | A member holding the cluster PSK can write such a key and make the receiver's chitchat task panic |
| `fred` 10.1.0 | Commands the caller has abandoned are no longer written after a reconnect; a full command channel no longer leaks the queued count; cluster `ASK` redirects go to the target node; array replies shaped like pubsub frames are no longer swallowed; `ExclusiveConnection::request_response` returns the IO error `Connection closed before reply.` on EOF instead of Null | A Task admission, cancellation or checkpoint already reported as failed can land late after Redis recovers; commands on a low-traffic connection wait until the command timeout; writing a new key during slot migration fails and stops the whole cluster client from reconnecting; after one swallowed reply every reply on the same connection is misaligned; a connection closed during the handshake by a port proxy or a restarting node is reported by `fail_fast` as `Protocol Error: Expected string.`, and without a password the PING handshake silently passes on a closed connection |
| `sqlx-core` 0.9.0 | When a connection returns to a closed pool, exceeds its age, or fails the check, it is dropped directly, and no extra ping follows a passed check; flush and shutdown on a TLS connection no longer wait for the server to reply | While the database is black-holed, pool slots stay occupied until the kernel gives up TCP retransmission |

Cargo reads `[patch.crates-io]` only from the root workspace, so an application depending on kxed does not get the patch table from the kxed repository. An application that enables `task-postgres`, `task-mysql`, `seaorm-postgres`, `seaorm-mysql`, `auth-postgres`, `auth-mysql`, `session-postgres` or `session-mysql`, and an application that depends on `kxed-livecell-fly` directly without the facade and selects `seaorm-postgres` or `seaorm-mysql`, must write this patch table into its own root `Cargo.toml`; the default assembly and SQLite do not compile the sqlx-core network drivers and do not need it:

```toml
[patch.crates-io]
sqlx-core = { git = "https://github.com/StringKe/kxed.git" }
```

The `sqlx-core` copy exports the compile-time marker `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`, and the kxed crates that use it under the PostgreSQL and MySQL drivers reference it at compile time: forgetting the patch table fails the build instead of silently using the upstream release.

`cargo xtask docs-check` verifies that the code blocks here and this table cover every patch in the root `Cargo.toml`, and `cargo xtask readme-consumer --patch-guard` adds `task-postgres` to the quick-start project and proves that the build fails without the table and passes once this section's table is appended. The patches stay until an upstream release contains the same fixes; removal conditions are in [`third_party/README.md`](../../third_party/README.md).

## Platform support

| Platform | Status |
|---|---|
| Linux (x86_64, aarch64) | Deployment platform. Deployment templates, multi-process gates and fault-injection records all run on Linux |
| macOS | Local development, test and benchmark platform; fault injection such as network partitions and slow disks needs the Linux kernel, is recorded as UNKNOWN for macOS host processes, and runs in Linux containers such as OrbStack instead |
| Windows | Not supported. Product crates have non-Unix compile branches, but there is no build or test evidence, and building from the workspace root fails in the benchmark crate |

## Documentation and examples

- [Documentation index](../README.md): the entry point for tutorials, contracts, design, configuration and verification.
- [Glossary](../GLOSSARY.md): the English and Chinese terms used across the documents.
- [Examples](../../examples/README.md): a minimal application, a full backend, plugins and Livecell examples.
- [Fly tutorial](../FLY-GUIDE.md): build a CRUD application from scratch and wire up login, tenants and sessions.
- [Deployment guide](../../deploy/README.md): Compose, EC2, Kubernetes and observability.
- [Scaling guide](../SCALING.md): the data to replace and the configuration to check when going from one process to many.
- [Upgrading guide](../UPGRADING.md): migration steps for breaking changes and search patterns to find old code.
- [Known issues](../KNOWN-ISSUES.md): unfixed defects and unverified behaviour that affect applications, plus the repository's own verification gaps.
- [Contributing](../../CONTRIBUTING.md): code conventions, tests and commit requirements.
- [Changelog](../../CHANGELOG.md): user-visible behaviour changes, recorded under Unreleased before a release.
- [Release process](../RELEASING.md): pre-push release checks; version numbers, crate release order and post-release checks for when publishing to crates.io is decided.

## Verification

The full local gate:

```bash
cargo xtask gate
```

Gate order and how to resume after a failure are in [Contributing](../../CONTRIBUTING.md#本地门禁). Performance thresholds are in [Performance and capacity acceptance](../BENCH.md), and actual run results in the [verification records](../verification/README.md). A historical result only proves the revision it records.
