use crate::handle::{tcp_pair, CountingHandler, EchoHandler, FabricHandle};
use crate::types::{
    AskErr, AskHandlerError, Dest, Envelope, MailboxHandler, NodeId, Reject, MAX_PAYLOAD,
};
use bytes::Bytes;
use std::sync::Arc;
use std::time::Duration;

include!("tests/support.rs");
include!("tests/local_lifecycle.rs");
include!("tests/tell_credit.rs");
include!("tests/ask_errors.rs");
include!("tests/presence_backpressure.rs");
include!("tests/ask_credit.rs");
include!("tests/topic.rs");
include!("tests/identity_gossip.rs");
