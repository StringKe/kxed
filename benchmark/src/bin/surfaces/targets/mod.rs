mod auth;
mod cache;
mod dispatch;
mod durable_events;
mod events;
mod fabric;
mod fanout;
mod http;
mod livecell;
mod presence;
mod redis;
mod resident;
mod seaorm;
mod search;
#[cfg(test)]
mod selfcheck;
mod sqlite_shared;
pub(crate) mod support;
mod tasks;
mod tcp;
mod udp;
mod ws;
mod ws_auth;

use crate::load::SetupFuture;

/// `modes[0]` 必须是 `kxed`，其余为外部对照；`clients` 是每进程基线闭环的客户端数，过载阶段翻倍。
pub(crate) struct Surface {
    pub id: &'static str,
    pub name: &'static str,
    pub modes: &'static [&'static str],
    pub clients: usize,
    pub setup: fn(String) -> SetupFuture,
}

pub(crate) const ALL: &[Surface] = &[
    Surface {
        id: "S1",
        name: "Fabric local ask",
        modes: &["kxed", "tokio"],
        clients: 16,
        setup: |mode| Box::pin(fabric::setup(mode)),
    },
    Surface {
        id: "S2",
        name: "Fabric ask over a loopback TCP session",
        modes: &["kxed", "tokio"],
        clients: 16,
        setup: |mode| Box::pin(fabric::setup_session(mode)),
    },
    Surface {
        id: "S3",
        name: "HTTP GET 2B keep-alive",
        modes: &["kxed", "axum", "secured"],
        clients: 16,
        setup: |mode| Box::pin(http::setup(mode)),
    },
    Surface {
        id: "S4",
        name: "HTTP GET with session, auth and authz",
        modes: &["kxed", "jwt", "plain", "secured"],
        clients: 16,
        setup: |mode| Box::pin(auth::setup(mode)),
    },
    Surface {
        id: "S5",
        name: "WebSocket echo 64B",
        modes: &["kxed", "axum"],
        clients: 16,
        setup: |mode| Box::pin(ws::setup(mode)),
    },
    Surface {
        id: "S6",
        name: "WebSocket topic fan-out",
        modes: &["kxed", "axum"],
        clients: 4,
        setup: |mode| Box::pin(fanout::setup(mode)),
    },
    Surface {
        id: "S7",
        name: "business TCP echo 64B",
        modes: &["kxed", "tokio"],
        clients: 16,
        setup: |mode| Box::pin(tcp::setup(mode)),
    },
    Surface {
        id: "S8",
        name: "business UDP echo 64B",
        modes: &["kxed", "tokio"],
        clients: 16,
        setup: |mode| Box::pin(udp::setup(mode)),
    },
    Surface {
        id: "S9",
        name: "Presence push and route",
        modes: &["kxed"],
        clients: 16,
        setup: |mode| Box::pin(presence::setup(mode)),
    },
    Surface {
        id: "S10",
        name: "Event emit to local listener",
        modes: &["kxed", "tokio"],
        clients: 16,
        setup: |mode| Box::pin(events::setup(mode)),
    },
    Surface {
        id: "S11",
        name: "Task submit and result",
        modes: &["kxed", "memory"],
        clients: 16,
        setup: |mode| Box::pin(tasks::setup(mode)),
    },
    Surface {
        id: "S12",
        name: "Task submit and result on shared storage",
        modes: &["kxed", "mysql", "valkey"],
        clients: 16,
        setup: |mode| Box::pin(tasks::setup_shared(mode)),
    },
    Surface {
        id: "S12b",
        name: "Task submit and result on shared TiDB storage",
        modes: &["kxed"],
        clients: 16,
        setup: |mode| Box::pin(tasks::setup_tidb(mode)),
    },
    Surface {
        id: "S13",
        name: "Resident call throughput and latency",
        modes: &["kxed"],
        clients: 16,
        setup: |mode| Box::pin(resident::setup(mode)),
    },
    Surface {
        id: "S15",
        name: "dispatch call",
        modes: &["kxed", "tokio"],
        clients: 16,
        setup: |mode| Box::pin(dispatch::setup(mode)),
    },
    Surface {
        id: "S16",
        name: "Livecell event round-trip",
        modes: &["kxed"],
        clients: 16,
        setup: |mode| Box::pin(livecell::setup(mode)),
    },
    Surface {
        id: "S17",
        name: "cache plugin get/set",
        modes: &["kxed", "moka"],
        clients: 16,
        setup: |mode| Box::pin(cache::setup(mode)),
    },
    Surface {
        id: "S18",
        name: "redis plugin SET/GET",
        modes: &["kxed", "fred"],
        clients: 16,
        setup: |mode| Box::pin(redis::setup(mode)),
    },
    Surface {
        id: "S19",
        name: "seaorm plugin query",
        modes: &["kxed", "sea-orm"],
        clients: 16,
        setup: |mode| Box::pin(seaorm::setup(mode)),
    },
    Surface {
        id: "S23",
        name: "search plugin retrieval and grouped count",
        modes: &["kxed", "meilisearch", "typesense", "clickhouse"],
        clients: 16,
        setup: |mode| Box::pin(search::setup(mode)),
    },
    Surface {
        id: "S24",
        name: "Fly Resource table sort, page and filter event",
        modes: &["kxed"],
        clients: 16,
        setup: |mode| Box::pin(livecell::fly::setup(mode)),
    },
    Surface {
        id: "S25",
        name: "HTTP POST 4KiB JSON body keep-alive",
        modes: &["kxed", "axum"],
        clients: 16,
        setup: |mode| Box::pin(http::setup_body(mode)),
    },
    Surface {
        id: "S26",
        name: "Event emit with durable subscribers",
        modes: &["kxed", "fanout4"],
        clients: 16,
        setup: |mode| Box::pin(durable_events::setup(mode)),
    },
    Surface {
        id: "S26b",
        name: "Event emit with durable subscribers on shared PostgreSQL storage",
        modes: &["kxed", "fanout4"],
        clients: 16,
        setup: |mode| Box::pin(durable_events::setup_shared(mode)),
    },
    Surface {
        id: "S27",
        name: "Business writes and Task submits on one SQLite file",
        modes: &["kxed", "split"],
        clients: 16,
        setup: |mode| Box::pin(sqlite_shared::setup(mode)),
    },
    Surface {
        id: "S28",
        name: "WebSocket echo with a role check on every frame",
        modes: &["kxed", "sqlite", "paced", "plain"],
        clients: 16,
        setup: |mode| Box::pin(ws_auth::setup(mode)),
    },
];

pub(crate) fn find(id: &str) -> Option<&'static Surface> {
    ALL.iter()
        .find(|surface| surface.id.eq_ignore_ascii_case(id))
}
