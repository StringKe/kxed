use crate::handle::{tcp_pair, CountingHandler, EchoHandler, FabricHandle};
use crate::types::{
    AskErr, AskHandlerError, Dest, Envelope, MailboxHandler, NodeId, Reject, MAX_PAYLOAD,
};
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;

include!("support.rs");
include!("local_lifecycle.rs");
include!("tell_credit.rs");
include!("ask_errors.rs");
include!("presence_backpressure.rs");
include!("ask_credit.rs");
include!("topic.rs");
include!("identity_gossip.rs");
