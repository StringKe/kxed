pub use crate::app::cli::{exit_code, record_argv};
pub use crate::app::supervised::run_main;
pub use crate::mailbox::{
    dispatch_error_from_reject, dispatch_local_until, dispatch_remote, dispatch_remote_until,
    dispatch_remote_until_detailed, dispatch_reply_bytes, dispatch_request, dispatch_request_bytes,
    dispatch_route, DispatchCall, DispatchError, DispatchFuture, DispatchProbe,
    DispatchRegistration, DispatchRemoteError, DispatchReply, DispatchRequest, DispatchRoute,
    EncodedLocal, ExactLocal, ReplyChecked, ReplyProbe, ReplyRejected, ReplyUnchecked, ReplyWire,
    SelectEncoded, SelectExact, WireExact, DISPATCH_KIND,
};
pub use crate::serialization::postcard_bytes_prefixed;
pub use bytes::Bytes;
pub use inventory;
pub use kxed_core::command;
pub use kxed_core::{config_section, ConfigCheckOutcome, ConfigError, ConfigSection};
pub use kxed_core::{
    key_of, AppCtx, AppErr, CallFailure, FailureClass, SectionCheck, SideEffectFailure, WireShape,
    WireSurface,
};
pub use kxed_core::{
    AppCtx as __AppCtx, AppErr as __AppErr, WireShape as __WireShape, WireSurface as __WireSurface,
};
pub use kxed_event::__inventory;
pub use kxed_event::{
    __event_codec, decode_payload, event_json_result, payload_bytes, postcard_from, DurableOnName,
    Event, EventCodecRegistration, EventJsonError, EventJsonResult, EventOn, EventOnOutcome,
    OnCall, OnDelivery, OnFuture,
};
pub use kxed_fabric::AskHandlerError;
pub use kxed_resident::{
    __ResidentResult, accepts_message, decode_reply, decodes, dispatch_message, encode_message,
    erased_handle, erased_resident, resident_wire_shape, validate_residents, HandlesAttribute,
    MessageHandlerRegistration, Resident, ResidentCall, ResidentCallError, ResidentCtx,
    ResidentMessage, ResidentRegistration, ResidentReply, MAX_RESIDENT_MESSAGE_BYTES,
};
pub use kxed_task::{
    __TaskResult, ExclusivePolicy, MapReduceTask, MapReport, MapTask, RetryPolicy, TaskMode,
    TaskPriority, TaskRate, TaskRegistration, TaskSpec, UniquePolicy, DEFAULT_TASK_INPUT_BYTES,
    DEFAULT_TASK_RESULT_BYTES,
};
pub use serde as __serde;
pub use serde_json as __serde_json;
