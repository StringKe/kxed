# Runtime model

kxed combines network services, background tasks, events and stateful entities in one Rust codebase. The same binary can run as one process or as several. The application chooses the business semantics; the framework chooses where they execute.

This page explains how to choose a capability and where its boundaries lie. It is the English translation of the [Chinese runtime model](../MODEL.md). Exact API and error contracts are in the [product specification](../SPEC.md), internals in the [implementation design](../DESIGN.md), and runnable steps in the [getting-started guide](guide/README.md).

## Choosing execution semantics

| Need | Capability | What completion means |
| --- | --- | --- |
| Respond to network clients | HTTP, WebSocket, TCP, UDP | The accepting process runs the handler; the protocol decides the response and delivery guarantees |
| Submit background work with queryable state | Task | Admission and completion are separate; results are queried through a handle or TaskId |
| Create tasks periodically | Cron | One schedule produces many occurrences, each admitted with its own TaskId |
| Split work into parallel subtasks | Map | Waits for the subtasks to finish and returns a count summary |
| Split and then aggregate results | MapReduce | Consumes a bounded result stream by ordinal and runs reduce |
| Compute on an executing process and get a typed result back | Result dispatch | Waits for the function result or an explicit error |
| Notify subscribers | Event | A default `#[on(E)]` subscriber runs once, only on the emitting process, at most once and with no durable replay (with `.within(&txn)` it and the `every_process` subscribers run at least once after the commit); an `every_process` subscriber attempts the work once on every live process; `ctx.emit` admits one persistent Task for each `durable` subscriber, which runs at least once |
| Operate on one account, room or other stateful entity | Resident | Locates the owner by business ID; calls to one entity run serially |
| Send messages to online connections | Presence, push, broadcast | Locates connections and writes into bounded send queues; not a business acknowledgement |

Task, Event and Resident have different lifecycles. Work that must survive restarts uses durable Tasks; work that must be serialized per entity uses Resident; work that only notifies subscribers on currently live processes uses Event, and a subscriber whose side effect must not be lost is declared `durable`.

## One process and many processes

A plain request runs its handler on the process that accepted it. Adding processes adds ingress and execution capacity; it does not split the serial computation inside one handler. Data that needs parallel processing is sharded explicitly by the business with Map or MapReduce.

An `#[on(E, every_process)]` subscription scales with the process count: N processes run it N times, so use it only for work every process must do, such as refreshing an in-process cache. Default and `durable` subscriptions do not scale with the process count; the criteria are in the [scaling guide](../SCALING.md#按进程数放大的订阅).

Processes of the old and new versions call each other during a rolling release. Business payloads are encoded by field name, and compatibility follows serde rules alone: add a field with `#[serde(default)]`, remove a field freely, and a changed type fails explicitly at decode instead of misaligning; the rules are in [SPEC section 7.10](../SPEC.md#710-载荷编码与兼容).

The default Task assembly uses durable storage. Instances sharing a database and namespace pick up work automatically, and Cron schedules and graph execution state are coordinated in the shared storage too. The data source is configured by the user and does not depend on the number of processes. Explicit in-memory execution keeps the same task API but offers no recovery after the whole group of processes stops. Detailed limits are in the [Task storage protocol](../../capabilities/task/STORAGE.md).

Resident picks the owner with [HRW](../GLOSSARY.md#框架内部机制) over the membership placement view, and the view takes effect only after [quorum](../GLOSSARY.md#部署与运维) members confirm it. The placement plane holds at most 32 live processes; going beyond that and the scaling steps are in the [scaling guide](../SCALING.md). When membership changes, the old owner deactivates and the new owner rebuilds the entity from business storage. Business code uses `ResidentRef`, never chooses a `NodeId`, and never moves Rust memory. Safe durable writes require the business storage to check the fence. When quorum or the takeover conditions do not hold, calls return `Unavailable`; see [Resident](../RESIDENT.md).

Scaling gains are limited by the amount of parallel work, the shared database, the network and hardware resources. Adding processes on one machine and adding independent hardware are different experiments, and performance conclusions must state the resource conditions.

## Where state lives

| State | Owner | After the process exits |
| --- | --- | --- |
| Admitted durable Tasks, Cron and graph state | The configured data source | Taken over and recovered from committed records |
| Explicit in-memory Tasks, Events and connection send queues | The current process | Not recovered |
| Resident business data | Application services and business storage | Rebuilt by the new owner in `activate` |
| Resident activated instances and mailboxes | The current owner | Memory is not copied; the entity is activated again |
| Livecell Rust components and sessions | The page owner | Remounted according to the recovery contract |
| Livecell restorable fields and URL | Browser snapshot and address bar | Re-authorized on remount, allowed fields restored |
| Plugin state | The current App | Released with the lifecycle and rebuilt on the next start |

The in-process cache, session store and rate-limit counters also keep their process boundaries. Data shared across instances must use the matching shared service: compile in the matching `session-redis`, `cache-redis`, `security-redis` or `cluster-backends` feature, register `RedisPlugin`, set `redis.url`, and set the matching `backend` to `redis`; only then do they use Redis. The framework never turns local state into distributed state on its own, and registering `RedisPlugin` does not change the in-process default; if a cluster should still keep one copy per process, acknowledge it explicitly in `fabric.allow_process_local`, otherwise startup fails.

## Admission, results and retries

Successful admission means the framework has taken on the work defined by the contract; it does not mean the business work is done. For a durable Task, successful admission means the database has confirmed it; a lost confirmation keeps a queryable TaskId and must not be read as "not executed".

A cancellation request can race with the commit of the final state. A timeout only means the caller got no result within its deadline; it cannot prove that no business side effect happened. At-least-once execution requires handlers to stay idempotent with stable business keys.

Insufficient capacity returns `Busy`, 503 or the bounded error of the protocol. Applications should bound the number of retries and the total deadline instead of hiding overload behind unbounded queues. Public error semantics are in the [SPEC](../SPEC.md), capacity and time budgets in [LIMITS](../LIMITS.md).

## Composition and lifecycle

`App::new()` installs the default framework assembly. Optional official integrations and business plugins join the same dependency graph through `App::plugin`. Applications can also depend on the core, capability and plugin crates directly and build their own composition root. The facade is a convenience entry point and creates no second set of types.

Fabric is the internal execution substrate, not a Plugin. Startup establishes Fabric first, then starts the Plugin graph, and opens admission last. Shutdown stops admission first, waits for admitted work, releases Plugin resources, and closes Fabric last.

A Plugin declares its dependencies and order with `declare` at registration, and its lifecycle is `build -> start -> ready -> begin_drain -> drain -> shutdown`. `begin_drain` and `drain` are two separate reverse-topological passes, so work being wound down does not lose its downstream services. Async tasks are managed by their owning Plugin; a synchronous blocking closure that has started cannot be preempted and must bound its own run time.

Use `Running::shutdown().await` or the signal-driven exit path of `App::run()` to wait for cleanup to finish. `Drop` cannot replace a full exit that can be awaited. To write a Plugin, see the [Plugin guide](../PLUGIN.md).

## Configuration and deployment

All configuration goes into one typed `ConfigRepository`. Configuration decides listeners, resource addresses, capacity and the capabilities this process enables; it does not enter business types or handler branches. Sources, defaults and error handling are in the [configuration reference](../CONFIGURATION.md).

`app`, `public` and `background` are deployment presets that select different runtime capabilities of the same binary; they are not three applications or public node types. Deployment steps are in the [deployment guide](../../deploy/README.md).

Started with a subcommand, the same binary does not serve; it runs one operations command and exits, for example to list dead letters or apply migrations. This command process reads the same configuration as the server, but it does not pick up Tasks, schedule Cron, host Residents or accept public connections, and it does not join the cluster.

Writes to shared storage take effect as usual and the serving processes carry them on. Calls that depend on online connections or the cluster view see only the command process itself, so inside a command an online query comes back empty, and `push`, `broadcast`, Resident calls and `#[dispatch]` are refused.

What each call does is listed in the [operations commands guide](guide/09-commands.md#what-each-capability-does-in-the-command-process), and the dispatch rule and the two command tiers are in [SPEC section 2](../SPEC.md#2-应用依赖和入口).

## Livecell, SDUI and Fly

Livecell owns the component lifecycle, the browser protocol, events and state recovery. SDUI provides base components for fields, layout, tables, actions and navigation. The standalone Fly crate combines Resource, CRUD, relations and service calls.

The server renders synchronously; asynchronous data loading happens in mount or event. The browser keeps pure UI state, and shareable queries go into the URL. Identity and data permissions are always decided on the server; a hidden button is not authorization.

With multiple instances, Livecell requests are forwarded transparently to the page owner. When the owner disappears, allowed fields and the URL are restored, but Rust private memory and uploads in progress are not. Idempotency of business writes cannot rely on the page lifecycle. The detailed contracts are in [Livecell](../LIVECELL.md), [SDUI](../SDUI.md) and [Fly](../FLY.md).
