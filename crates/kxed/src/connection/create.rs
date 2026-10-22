use super::{ConnCtx, ConnInner, ConnectionTermination, ConnectionWire};
use crate::outbound::{ClientFrameReceiver, ClientFrameSender};
use crate::runtime::Runtime;
use crate::AppCtx;
use kxed_core::RequestContext;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub(crate) fn create_connection(
    runtime: &Arc<Runtime>,
    wire: ConnectionWire,
    request: Option<RequestContext>,
) -> (ConnCtx, ClientFrameReceiver) {
    let termination = ConnectionTermination::new();
    let (out, receiver) =
        ClientFrameSender::channel(runtime.process_outbound_bytes.clone(), termination.clone());
    let app = request.clone().map_or_else(
        || AppCtx::new(runtime.plugin_state.clone()),
        AppCtx::with_request,
    );
    let ctx = ConnCtx {
        inner: Arc::new(ConnInner {
            id: runtime.presence.conns.alloc(),
            runtime: Arc::downgrade(runtime),
            presence: runtime.presence.clone(),
            topics: runtime.topics.clone(),
            out,
            wire,
            request,
            app,
            uid: Mutex::new(None),
            joined: Mutex::new(HashMap::new()),
            filter: Default::default(),
            termination,
            cleaned: AtomicBool::new(false),
        }),
    };
    let inserted = {
        let mut connections = runtime.connections.lock();
        let inserted = connections
            .insert(ctx.inner.id.0, Arc::downgrade(&ctx.inner))
            .is_none();
        if inserted {
            runtime.connection_count_add(1);
        }
        inserted
    };
    if inserted {
        runtime.publish_connection_count();
    }
    (ctx, receiver)
}
