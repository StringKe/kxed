pub use crate::app::cli::{exit_code, record_argv};
pub use crate::app::supervised::run_main;
pub use crate::mailbox::{
    DISPATCH_KIND, DispatchCall, DispatchError, DispatchFuture, DispatchProbe,
    DispatchRegistration, DispatchRemoteError, DispatchReply, DispatchRequest, DispatchRoute,
    EncodedLocal, ExactLocal, ReplyChecked, ReplyProbe, ReplyRejected, ReplyUnchecked, ReplyWire,
    SelectEncoded, SelectExact, WireExact, decode_dispatch_args, dispatch_error_from_reject,
    dispatch_local_until, dispatch_remote, dispatch_remote_until, dispatch_remote_until_detailed,
    dispatch_reply_bytes, dispatch_request, dispatch_request_bytes, dispatch_route,
};
pub use crate::position::{
    ProcedureTask, procedure_resident_call, procedure_resident_id, procedure_task_cancel,
    procedure_task_status, submit_procedure_task,
};
pub use crate::serialization::postcard_bytes_prefixed;
pub use bytes::Bytes;
pub use inventory;
pub use kxed_core::command;
pub use kxed_core::garde as __garde;
pub use kxed_core::{
    AppCtx, AppErr, CallFailure, FailureClass, SectionCheck, SideEffectFailure, WireShape,
    WireSurface, key_of,
};
pub use kxed_core::{
    AppCtx as __AppCtx, AppErr as __AppErr, WireShape as __WireShape, WireSurface as __WireSurface,
};
pub use kxed_core::{ConfigCheckOutcome, ConfigError, ConfigSection, config_section};
pub use kxed_macros::{dispatch, handles, task};
pub use kxed_runtime::event::__inventory;
pub use kxed_runtime::event::{
    __event_codec, DurableOnName, Event, EventCodecRegistration, EventJsonError, EventJsonResult,
    EventOn, EventOnOutcome, OnCall, OnDelivery, OnFuture, decode_payload, event_json_result,
    payload_bytes, postcard_from,
};
pub use kxed_runtime::fabric::AskHandlerError;
pub use kxed_runtime::procedure;
pub use kxed_runtime::resident::Handles;
pub use kxed_runtime::resident::{
    __ResidentResult, HandlesAttribute, MAX_RESIDENT_MESSAGE_BYTES, MessageHandlerRegistration,
    Resident, ResidentCall, ResidentCallError, ResidentCtx, ResidentMessage, ResidentRegistration,
    ResidentReply, accepts_message, decode_reply, decodes, dispatch_message, encode_message,
    erased_handle, erased_resident, resident_wire_shape, validate_residents,
};
pub use kxed_runtime::task::{
    __TaskResult, DEFAULT_TASK_INPUT_BYTES, DEFAULT_TASK_RESULT_BYTES, ExclusivePolicy,
    MapReduceTask, MapReport, MapTask, NormalTask, RetryPolicy, TaskCtx, TaskMode, TaskPriority,
    TaskRate, TaskRegistration, TaskSpec, UniqueConflict, UniquePolicy,
};
pub use serde as __serde;
pub use serde_json as __serde_json;
