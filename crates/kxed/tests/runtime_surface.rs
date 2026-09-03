use futures_util::StreamExt;
use kxed::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const WS_UID: &[u8] = b"runtime-ws";
const TCP_UID: &[u8] = b"runtime-tcp";
const UDP_UID: &[u8] = b"runtime-udp";
const UDP_BOUNDARY_UID: &[u8] = b"u";
const PANIC_UID: &[u8] = b"runtime-panic";

include!("runtime_surface/support.rs");
include!("runtime_surface/protocols.rs");
include!("runtime_surface/capabilities.rs");
include!("runtime_surface/udp.rs");
include!("runtime_surface/connections.rs");
include!("runtime_surface/lifecycle.rs");
include!("runtime_surface/config.rs");
include!("runtime_surface/http_pipeline_support.rs");
include!("runtime_surface/http_pipeline.rs");
include!("runtime_surface/default_assembly.rs");
include!("runtime_surface/helpers.rs");
include!("runtime_surface/management.rs");
