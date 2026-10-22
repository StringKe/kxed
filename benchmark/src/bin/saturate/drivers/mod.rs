mod capability;
mod fabric;
mod fabric_members;
mod fabric_session;
mod livecell;
mod network;
mod plugins;
mod search;
mod task;

use crate::run::Report;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub(crate) type DriverFuture = Pin<Box<dyn Future<Output = Result<Report, String>>>>;

pub(crate) struct Driver {
    pub id: &'static str,
    pub boundary: &'static str,
    pub run: fn(Duration) -> DriverFuture,
}

pub(crate) const ALL: &[Driver] = &[
    Driver {
        id: "L1",
        boundary: "Fabric payload 64KiB",
        run: |window| Box::pin(fabric::payload(window)),
    },
    Driver {
        id: "L2",
        boundary: "local Fabric mailbox 4096 items",
        run: |window| Box::pin(fabric::local_mailbox(window)),
    },
    Driver {
        id: "L3",
        boundary: "per-session app inbound 256 items, 8MiB",
        run: |window| Box::pin(fabric_session::session_inbound(window)),
    },
    Driver {
        id: "L3-out",
        boundary: "per-session app outbound 256 items, 8MiB",
        run: |window| Box::pin(fabric_session::session_outbound(window)),
    },
    Driver {
        id: "L4",
        boundary: "per-peer credit 256",
        run: |window| Box::pin(fabric::peer_credit(window)),
    },
    Driver {
        id: "L5",
        boundary: "ask slots 1024",
        run: |window| Box::pin(fabric::ask_slots(window)),
    },
    Driver {
        id: "L8",
        boundary: "Fabric members 32",
        run: |window| Box::pin(fabric_members::members(window)),
    },
    Driver {
        id: "L9",
        boundary: "WS/TCP owned connections 4096",
        run: |window| Box::pin(network::owned_connections(window)),
    },
    Driver {
        id: "L10",
        boundary: "HTTP listener connections 2x max_in_flight + 16 probe reserve",
        run: |window| Box::pin(network::listener_connections(window)),
    },
    Driver {
        id: "L11",
        boundary: "UDP address bindings 4096 and idle expiry",
        run: |window| Box::pin(network::udp_bindings(window)),
    },
    Driver {
        id: "L12-items",
        boundary: "TCP destination outbound 256 items",
        run: |window| Box::pin(network::destination(window, network::Destination::TcpItems)),
    },
    Driver {
        id: "L12-bytes",
        boundary: "TCP destination outbound 1MiB",
        run: |window| Box::pin(network::destination(window, network::Destination::TcpBytes)),
    },
    Driver {
        id: "L12-ws",
        boundary: "WebSocket destination outbound 1MiB",
        run: |window| {
            Box::pin(network::destination(
                window,
                network::Destination::WebSocket,
            ))
        },
    },
    Driver {
        id: "L13",
        boundary: "process outbound retained 64MiB",
        run: |window| Box::pin(network::process_outbound(window)),
    },
    Driver {
        id: "L14",
        boundary: "Event subscriber 256 items/1MiB, process 64MiB",
        run: |window| Box::pin(capability::event::subscribers(window)),
    },
    Driver {
        id: "L15",
        boundary: "Task ready 1024 items, 64MiB, Normal concurrency",
        run: |window| Box::pin(task::ready_queue(window)),
    },
    Driver {
        id: "L16",
        boundary: "Task in-memory scheduled 4096 items, 128MiB, horizon",
        run: |window| Box::pin(task::scheduled_queue(window)),
    },
    Driver {
        id: "L17",
        boundary: "Task graph per-root children, in-flight, bytes and global",
        run: |window| Box::pin(task::graph_children(window)),
    },
    Driver {
        id: "L19",
        boundary: "Task in-memory result ownership 4096 items, 128MiB, TTL",
        run: |window| Box::pin(task::result_ownership(window)),
    },
    Driver {
        id: "L20",
        boundary: "Task in-memory Cron schedule and occurrence",
        run: |window| Box::pin(task::cron_capacity(window)),
    },
    Driver {
        id: "L22",
        boundary: "Presence route slots 262144",
        run: |window| Box::pin(capability::presence::routes(window)),
    },
    Driver {
        id: "L22B",
        boundary: "Presence uid bytes 64MiB",
        run: |window| Box::pin(capability::presence::uid_bytes(window)),
    },
    Driver {
        id: "L23-conn",
        boundary: "topic memberships per connection 256",
        run: |window| {
            Box::pin(network::topic_memberships(
                window,
                network::TopicScope::Connection,
            ))
        },
    },
    Driver {
        id: "L23-proc",
        boundary: "topic memberships per process 65536",
        run: |window| {
            Box::pin(network::topic_memberships(
                window,
                network::TopicScope::Process,
            ))
        },
    },
    Driver {
        id: "L23-keys",
        boundary: "topic key bytes 16MiB",
        run: |window| {
            Box::pin(network::topic_memberships(
                window,
                network::TopicScope::KeyBytes,
            ))
        },
    },
    Driver {
        id: "L24",
        boundary: "Livecell pages 512 global, 4 per session, with retired and outcome replay churn",
        run: |window| Box::pin(livecell::pages(window)),
    },
    Driver {
        id: "L24-push",
        boundary: "Livecell session push channel 128 items/16MiB, lagged marker past the budget",
        run: |window| Box::pin(livecell::session_push(window)),
    },
    Driver {
        id: "L24-forward",
        boundary: "Livecell access-node WS push channel 32 messages/32MiB, whole-message drop past the budget",
        run: |window| Box::pin(livecell::forwarded_push(window)),
    },
    Driver {
        id: "L25",
        boundary: "plugin managed tasks 1024, name 256 bytes",
        run: |window| Box::pin(plugins::managed_tasks(window)),
    },
    Driver {
        id: "L26",
        boundary: "Resident active instances 16384",
        run: |window| Box::pin(capability::resident::instances(window)),
    },
    Driver {
        id: "L31",
        boundary: "process blocking pool 1..=32 workers, queue 1024",
        run: |window| Box::pin(plugins::blocking_queue(window)),
    },
    Driver {
        id: "L32",
        boundary: "security body limit, forwarded header 2048 bytes, rate buckets 65536",
        run: |window| Box::pin(plugins::request_limits(window)),
    },
    Driver {
        id: "L32-head",
        boundary: "HTTP/1 connection read/write buffer 16KiB, oversized request head 431",
        run: |window| Box::pin(plugins::request_heads(window)),
    },
    Driver {
        id: "L39-body",
        boundary: "HTTP in-flight request body budget, max_body_bytes sized bodies",
        run: |window| Box::pin(plugins::in_flight_body(window)),
    },
    Driver {
        id: "L40-redis",
        boundary: "durable terminal records under result_ttl grace, Redis memory",
        run: |window| Box::pin(task::terminal_grace(task::Backend::Redis, window)),
    },
    Driver {
        id: "L40-sql",
        boundary: "durable terminal records under result_ttl grace, PostgreSQL storage",
        run: |window| Box::pin(task::terminal_grace(task::Backend::Sql, window)),
    },
    Driver {
        id: "L48-search",
        boundary: "search page limit 1000, offset + limit 10000, raw SQL row cap",
        run: |window| Box::pin(search::query_limits(window)),
    },
    Driver {
        id: "L49-search",
        boundary: "search sync outbox key 255 bytes, engine batch bytes, dead letter",
        run: |window| Box::pin(search::outbox_batches(window)),
    },
    Driver {
        id: "L33",
        boundary: "session record 1MiB, memory pools 256MiB",
        run: |window| Box::pin(plugins::memory_store(window)),
    },
    Driver {
        id: "L34",
        boundary: "auth password concurrency 32, memory/work budget",
        run: |window| Box::pin(plugins::password(window)),
    },
    Driver {
        id: "L36",
        boundary: "local cache weighted bytes and entries",
        run: |window| Box::pin(plugins::local_cache(window)),
    },
    Driver {
        id: "L37",
        boundary: "redis pool 256, command buffer",
        run: |window| Box::pin(plugins::command_buffer(window)),
    },
    Driver {
        id: "L38",
        boundary: "seaorm pool 256",
        run: |window| Box::pin(plugins::seaorm_pool(window)),
    },
];
