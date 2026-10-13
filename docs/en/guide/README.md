# kxed getting-started guide

The guide is split into pages by topic; each page is a standalone project that gives the complete runnable code first, then the verification commands and common variations.

## Pages

1. [Starting point](01-start.md): one binary, one HTTP route
2. [HTTP routes](02-http.md): handlers, `#[derive(ConfigSection)]`, route group middleware, context methods, `AppErr`, the Idempotency-Key header, the shortest relational database version and automated tests
3. [WebSocket](03-websocket.md): connections, topic broadcast, push and connection liveness
4. [Background tasks](04-tasks.md): `#[task]`, the submit builder and `output()`, retries, dead letters, queues and calling third-party HTTP APIs
5. [Cron](05-cron.md): periodic schedules, custom metrics, catch-up and overlap, changing and cancelling
6. [Resident](06-resident.md): stateful rooms, rebuild and call errors
7. [Event subscriptions](07-events.md): `emit`, the three kinds of `#[on]` and durable deduplication
8. [Configuration](08-config.md): typed sections, source precedence and the config check
9. [Operations commands](09-commands.md): the commands built into the binary, `#[derive(Command)]` and the command process
10. [Running several processes](10-cluster.md): two processes as one cluster, placement and quorum
11. [Result dispatch](11-dispatch.md): waiting for one function result, error classes and resending
12. [Search](12-search.md): connecting a database with `SeaOrmPlugin`, creating business tables with `SeaOrmPlugin::migrate`, then archiving and full-text search
13. [Authentication](13-auth.md): login, protected routes and revocation
14. [HTTP extras](14-http-extras.md): SSE, uploads, static files, localized messages, templates, per-account rate limits, cache, object storage and authorization
15. [TLS and gRPC](15-tls-grpc.md): HTTP/2, in-process TLS and gRPC
16. [Relational database](16-database.md): table migrations, a paginated list, CRUD, request body validation and role-protected writes
17. [Notifications](17-notifications.md): an inbox written in the business transaction, online push, read state and dead-letter replay
18. [Troubleshooting](troubleshooting.md): from symptom to cause

## How to read

Every page starts from an empty directory: create `Cargo.toml`, `src/main.rs` and the other files from its "Write the code" section and it runs, so you can start from any page. The reference implementation that puts every capability into one binary is [`examples/full-backend`](../../../examples/full-backend/README.md).

The verification commands assume the process runs with `cargo run` in another terminal, and that `127.0.0.1:8080/tcp` is not taken by another program. Restart the process after changing code before verifying. `<n>` in the expected output stands for a positive integer, such as a counter that grows with uptime or a process pid. When the result differs from the expectation, see [Troubleshooting](troubleshooting.md).

The guide answers "how". Capability boundaries, state machines and capacity contracts live in [`MODEL.md`](../MODEL.md), [`SPEC.md`](../../SPEC.md) and [`RESIDENT.md`](../../RESIDENT.md); the guide links to them without repeating them. This is the English translation of the [Chinese guide](../../guide/README.md). Unfamiliar terms are defined in the Chinese [glossary](../../GLOSSARY.md); start with the nine must-read terms listed at its top. Depending directly on `kxed-core` and the capability crates is for plugin authors, see [`PLUGIN.md`](../../PLUGIN.md).

## What to read next

| What you want to do next | Read |
|---|---|
| Add business state that is ready-made or built synchronously from configuration (a mailer, an HTTP client) | `App::provide` or `App::provide_with`, see [the context methods of HTTP routes](02-http.md#context-methods) |
| Connect a relational database, create business tables and run migrations at startup | The complete CRUD project is [Relational database](16-database.md), and the essentials are in [the relational database section of HTTP routes](02-http.md#relational-database); the [SeaORM plugin](../../../plugins/seaorm/README.md): `SeaOrmPlugin` provides the connection pool, health probe and shutdown, a handler fetching the connection and running a query is in [State 与 lifecycle](../../../plugins/seaorm/README.md#state-与-lifecycle), and [business table migrations](../../../plugins/seaorm/README.md#业务表迁移) are written as `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))`, and the Fly account table migrations join the same `Migrator`, see [表与迁移 in the Fly tutorial](../../FLY-GUIDE.md#表与迁移); full-text search over business tables is in [Search](12-search.md) |
| Add background services, health checks, shutdown cleanup or your own HTTP middleware | [`PLUGIN.md`](../../PLUGIN.md); its section 1 gets a Plugin running in five minutes |
| Pick official plugins such as SeaORM, Security, Session, Cache, Redis, Object Store or Templates | The [official plugin index](../../../plugins/README.md), with the facade feature and configuration entry point of each plugin |
| Look up the default, environment variable form and check scope of any configuration key | The [configuration reference](../../CONFIGURATION.md) |
| Public exposure, trusting source addresses and the cluster trust boundary | [`SECURITY.md`](../../../SECURITY.md) |
| Put entities such as rooms and accounts on real storage and understand the takeover gate, fences and fault-tolerance boundaries | [`RESIDENT.md`](../../RESIDENT.md) |
| Browser cookie login, the boundary between JWT, revocable tokens and sessions, and shared authentication storage across processes | [`AUTH.md`](../../AUTH.md) |
| Deploy gateways and workers separately and resend dispatch calls by error code | The [result-dispatch example](../../../examples/result-dispatch/README.md) |
| A standalone application with tests for SSE, uploads, static files, in-process TLS and HTTP/2 | The [http-features example](../../../examples/http-features/README.md) |
| Send transactional mail, retrying or dead-lettering by the SMTP result | The [mailer example](../../../examples/mailer/README.md) |
| Share the HTTP port with a gRPC service generated from `.proto` | The [grpc example](../../../examples/grpc/README.md) |
| Switch to an external search engine, sync deletions and run a full import | The [search example](../../../examples/search/README.md); engines and configuration are in [Search](../../../plugins/search/README.md) |
| Understand what the framework provides, where its boundaries are, and how the lifecycles of Task and Event differ | [`MODEL.md`](../MODEL.md) is the mental model and [`SPEC.md`](../../SPEC.md) the itemized product behaviour |
| Write CRUD and related pages | The [Fly tutorial](../../FLY-GUIDE.md) and the [Fly contract](../../FLY.md) |
| Write your own components with Livecell alone and understand mount, event, render and remount | The [Livecell runtime contract](../../LIVECELL.md) and the [livecell-foundation example](../../../examples/livecell-foundation/README.md) |
| Use table, field, action and panel components | The [SDUI contract](../../SDUI.md); custom fields and themes are in the [extension guide](../../LIVECELL-COMPONENT.md) |
| Add created, updated and soft-deleted audit columns to business tables, with the actor from `current_actor()` | [Audit fields](../../AUDIT.md) |
| Keep Resident state in SQL and reject late writes from the predecessor with the fence | [`examples/resident-sql`](../../../examples/resident-sql/README.md) |
| A complete multi-tenant back office with password plus TOTP login, tenant and row-level authorization, and remounting across nodes | The [fly-tenant example](../../../examples/fly-tenant/README.md) |
| Livecell page forwarding, cross-process push, shared uploads and remounting with several processes | The [livecell-cluster example](../../../examples/livecell-cluster/README.md) |
| Replace business TCP framing with your own protocol | The [custom-tcp-framer example](../../../examples/custom-tcp-framer/README.md) |
| Dependencies, resources, managed tasks and exit of a custom Plugin | The [plugin-lifecycle example](../../../examples/plugin-lifecycle/README.md) |
| Task priorities, queue isolation and dead-letter operations | The [task-queues example](../../../examples/task-queues/README.md) |
| Combine official plugins such as Security and Session in one binary | The [plugin-stack example](../../../examples/plugin-stack/README.md) |
| Define an SDUI field in the application's own crate | The [livecell-custom-field example](../../../examples/livecell-custom-field/README.md) |
| Deploy to containers, EC2 or Kubernetes | [`deploy/`](../../../deploy/README.md); the image of your own application is in [Packaging your own application](../../../deploy/README.md#打包自有应用), together with "Multiple processes and data" in the [`README.md`](../README.md#multiple-processes-and-data) |
| Size capacity and check the performance gates and current evidence | [`BENCH.md`](../../BENCH.md) |
| Grow from one process to several, replacing process-local data and checking configuration | The [scaling guide](../../SCALING.md) |
| Cross-machine networking, PSK rotation and wire compatibility across versions | [Fabric transport](../../FABRIC-TRANSPORT.md) |
| Migrate breaking changes one by one after upgrading kxed | The [upgrade guide](../../UPGRADING.md) |
| Look up unfixed defects that affect applications and behaviour without verification evidence | "Known issues that affect applications" in [known issues](../../KNOWN-ISSUES.md) |

[`examples/full-backend`](../../../examples/full-backend/README.md) covers every capability of the pages in one binary, adding business TCP, business UDP, Map and MapReduce, a settlement Task with placement affinity, and the Security, Session, Cache, SeaORM and Auth official plugins; the WebSocket uid comes from the JWT subject, and the push, broadcast and heavy Task entry points require an operator JWT.
