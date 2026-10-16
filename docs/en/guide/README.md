# kxed getting-started guide

The guide is split into pages by topic; each page is a standalone project that gives the complete runnable code first, then the verification commands and common variations.

## Pages

1. [Starting point](01-start.md): one binary, one HTTP route
2. [HTTP routes](02-http.md): handlers, `#[derive(ConfigSection)]`, route group middleware, context methods, `AppErr`, the Idempotency-Key header, the shortest relational database version and automated tests
3. [WebSocket](03-websocket.md): connections, topic broadcast, push, browser channel subscriptions, presence channel member lists, disconnecting a user and connection liveness
4. [Background tasks](04-tasks.md): `#[task]`, the submit builder and `output()`, retries, failed hooks, chains with `.then` and `.catch`, unique Tasks, batch progress, dead letters, priorities, queues and pausing them, exclusive keys, rate limits and global concurrency
5. [Cron](05-cron.md): periodic schedules, custom metrics, catch-up and overlap, changing and cancelling
6. [Resident](06-residents.md): stateful rooms, rebuild and call errors
7. [Event subscriptions](07-events.md): `emit`, the three kinds of `#[on]` and durable deduplication
8. [Configuration](08-config.md): typed sections, source precedence and the config check
9. [Operations commands](09-commands.md): the commands built into the binary, `#[derive(Command)]` and the command process
10. [Running several processes](10-cluster.md): two processes as one cluster, placement and quorum
11. [Result dispatch](11-dispatch.md): waiting for one function result, error classes and resending
12. [Search](12-search.md): connecting a database with `SeaOrmPlugin`, creating business tables with `SeaOrmPlugin::migrate`, then archiving and full-text search
13. [Authentication](13-auth.md): login, protected routes, revocation, password confirmation before a password change and the entry to TOTP management, roles and permissions, URL-based authorization, object-level authorization and `TaskIdentity` for authorizing on the initiator's behalf
14. [HTTP extras](14-http-extras.md): SSE, uploads, static files, localized messages, templates, per-account rate limits, cache and object storage
15. [TLS, HTTP/2 and gRPC](15-tls-grpc.md): HTTP/2, in-process TLS, the client IP behind reverse proxies and gRPC
16. [Relational database](16-database.md): a paginated list, CRUD, route model binding, request body validation, role-protected writes, tenant isolation, transactions replayed on conflict, a second database and optimistic locking
17. [Notifications](17-notifications.md): an inbox written in the business transaction, online push, read state and dead-letter replay
18. [Signed URLs, encryption and webhooks](18-signing-webhooks.md): `app.key`, signed links, encrypted cookies, inbound webhook verification and replay deduplication
19. [JSON API](19-api.md): paginated lists, OpenAPI documents from `router.api`, calling third-party HTTP APIs and user registration and sign-in
20. [Migrations and demo data](20-migrations.md): writing migrations, rolling back and reapplying with the `migrate` commands, seeders, factories and test databases

To go from symptom to cause, see [Troubleshooting](troubleshooting.md); it is not a standalone project and carries no number.

## How to read

Every page starts from an empty directory: create `Cargo.toml`, `src/main.rs` and the other files from its "Write the code" section and it runs, so you can start from any page. The reference implementation that combines most backend capabilities in one binary is [`examples/full-backend`](../../../examples/full-backend/README.md); its README lists what it covers and points the rest to their own runnable sources.

The verification commands assume the process runs with `cargo run` in another terminal, and that `127.0.0.1:8080/tcp` is not taken by another program. Restart the process after changing code before verifying. `<n>` in the expected output stands for a positive integer, such as a counter that grows with uptime or a process pid. When the result differs from the expectation, see [Troubleshooting](troubleshooting.md).

The guide answers "how". Capability boundaries, state machines and capacity contracts live in [`MODEL.md`](../MODEL.md), [`SPEC.md`](../../SPEC.md) and [`RESIDENT.md`](../../RESIDENT.md); the guide links to them without repeating them. This is the English translation of the [Chinese guide](../../guide/README.md). Unfamiliar terms are defined in the Chinese [glossary](../../GLOSSARY.md); start with the nine must-read terms listed at its top. Depending directly on `kxed-core` and the capability crates is for plugin authors, see [`PLUGIN.md`](../../PLUGIN.md).

## What to read next

| What you want to do next | Read |
|---|---|
| Add business state that is ready-made or built synchronously from configuration (a mailer, an HTTP client) | `App::provide` or `App::provide_with`, see [the context methods of HTTP routes](02-http.md#context-methods) |
| Connect a relational database, create business tables and run migrations at startup | The complete CRUD project is [Relational database](16-database.md), whose first section covers the feature, `database.url` and `ctx.db()?`; migration commands, seeders and test data are in [Migrations and demo data](20-migrations.md); the [SeaORM plugin](../../../plugins/seaorm/README.md): `SeaOrmPlugin` provides the connection pool, health probe and shutdown, a handler fetching the connection and running a query is in [State 与 lifecycle](../../../plugins/seaorm/README.md#state-与-lifecycle), and [business table migrations](../../../plugins/seaorm/README.md#业务表迁移) are written as `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))`, and the Fly account table migrations join the same `Migrator`, see [表与迁移 in the Fly tutorial](../../FLY-GUIDE.md#表与迁移); full-text search over business tables is in [Search](12-search.md) |
| Add background services, health checks, shutdown cleanup or your own HTTP middleware | [`PLUGIN.md`](../../PLUGIN.md); its section 1 gets a Plugin running in five minutes |
| Pick official plugins such as SeaORM, Security, Session, Cache, Redis, Object Store or Templates | The [official plugin index](../../../plugins/README.md), with the facade feature and configuration entry point of each plugin |
| Look up the default, environment variable form and check scope of any configuration key | The [configuration reference](../../CONFIGURATION.md) |
| Public exposure, trusting source addresses and the cluster trust boundary | [`SECURITY.md`](../../../SECURITY.md) |
| Put entities such as rooms and accounts on real storage and understand the takeover gate, fences and fault-tolerance boundaries | [`RESIDENT.md`](../../RESIDENT.md) |
| Browser cookie login, the boundary between JWT, revocable tokens and sessions, and shared authentication storage across processes | [`AUTH.md`](../../AUTH.md) |
| Authorize against a specific object, for example only the author may edit a post | [Object-level authorization in Authentication](13-auth.md#object-level-authorization); decisions and status codes are in [对象级授权 in the authentication contract](../../AUTH.md#对象级授权); the runnable version is `GET /reports/{id}` in full-backend |
| Call a third-party HTTP API, retry by the upstream outcome and replace the upstream in tests | [Calling third-party HTTP APIs in JSON API](19-api.md#calling-third-party-http-apis); failure classes and `HttpFake` are in the [http-client README](../../../plugins/http-client/README.md); the runnable version is `GET /rates/usd` in full-backend |
| Generate an OpenAPI document and an API reference page for JSON endpoints (Laravel's Scramble or L5-Swagger) | [OpenAPI documents in JSON API](19-api.md#openapi-documents): write `#[utoipa::path]` on the handler and `router.api(routes!(..))` in the route table; config keys and security schemes are in the [openapi README](../../../plugins/openapi/README.md); the runnable version is `/openapi.json` in full-backend |
| A JSON backend without Fly needs a users table, registration, sign-in and two-factor sign-in (Laravel Fortify, Loco's `/api/auth`) | [User accounts and sign-in in JSON API](19-api.md#user-accounts-and-sign-in): `AuthPlugin::new().with_accounts()` creates the tables and handlers register, sign in and change passwords with `ctx.accounts()?`; disabling, operator commands and TOTP management are in [SeaORM 账户表 in the auth README](../../../plugins/auth/README.md#seaorm-账户表) |
| Receive and verify webhook callbacks from third parties such as Stripe, GitHub or Standard Webhooks senders | [Receiving webhooks in Signed URLs, encryption and webhooks](18-signing-webhooks.md#receiving-webhooks); the signature format and time window are in [加密与签名 in SPEC](../../SPEC.md#加密与签名) |
| Several tenants share one table and reads and writes are isolated by the tenant of the logged-in identity | [Isolating data by tenant in Relational database](16-database.md#isolating-data-by-tenant) and [多租户作用域 in the SeaORM plugin](../../../plugins/seaorm/README.md#多租户作用域) |
| Keep a later submit from overwriting an earlier edit of the same record, connect a second database, or replay a whole transaction automatically on deadlocks and serialization conflicts | [Transactions, a second database and optimistic locking in Relational database](16-database.md#transactions-a-second-database-and-optimistic-locking) |
| Browsers subscribe to topics themselves and the server admits them by rule | [Channels and the browser client in WebSocket](03-websocket.md#channels-and-the-browser-client) |
| Show who is online in a room and tell the other members when someone joins or leaves | [presence channel in WebSocket](03-websocket.md#presence-channel) |
| Test routes, WebSocket and Tasks without opening a port, and freeze or move the clock | [Automated tests in HTTP routes](02-http.md#automated-tests) (`TestApp`, `TestClock`) and the [testing README](../../../crates/kxed/src/testing/README.md); tests of Livecell and Fly pages are in [组件测试驱动 in Livecell](../../LIVECELL.md#组件测试驱动) (`LiveTest`) |
| Send inbox messages and online notifications, and tell push, broadcast and notify apart | [Notifications](17-notifications.md); the difference between the three is in [push、broadcast 与 notify in the glossary](../../GLOSSARY.md#pushbroadcast-与-notify) |
| Answer 503 on business routes during a release or migration while your own browser still gets through | `down` and `up` in [Built-in commands](09-commands.md#built-in-commands); scope and multi-process behaviour are in [maintenance mode](../../../crates/kxed/src/protocol/http/maintenance/README.md) |
| Send 5xx responses, panics and finally failed Tasks to alerting or Sentry | The error reporting paragraph at the top of [Troubleshooting](troubleshooting.md); event sources and delivery are in the [error reporting contract](../../../crates/core/src/report/README.md) |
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

[`examples/full-backend`](../../../examples/full-backend/README.md) combines the capabilities of pages 2 to 10 (except custom commands), a paginated list, object-level authorization and outbound HTTP in one binary, adding business TCP, business UDP, Map and MapReduce, a settlement Task with placement affinity, and the Security, Session, Cache, SeaORM, Auth and HTTP client official plugins. Custom commands, Result dispatch, search, the HTTP extras of page 14, notifications, the tenants of page 16 and the Seeder and Factory of page 20 are not in it; each page is a runnable project itself, and the matching examples are in the table above and the full-backend README.
