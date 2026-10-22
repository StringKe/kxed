//! handler 面向应用与 plugin 的上下文和错误类型。

mod call_failure;
mod context;
mod error;
mod extract;
mod guard;
mod idempotency;
pub(crate) mod log_gate;
#[cfg(feature = "multipart")]
mod multipart;
mod negotiate;
#[cfg(test)]
mod negotiate_tests;
mod pagination;
mod retry;
#[cfg(feature = "validate")]
mod validate;
mod violation;

pub use call_failure::{call_failure_error_of, call_failure_status, CallFailure, FailureClass};
pub use context::{AfterResponse, AfterWork, AppCtx, AppCtxAccess};
#[cfg(feature = "sea-orm")]
pub use error::database;
pub use error::{
    AfterSideEffect, AppErr, AppErrCode, AppErrOrigin, CommandExit, SideEffectFailure,
};
pub use extract::{Form, Json, Path, Query};
pub use guard::{Authenticated, Guard};
pub use idempotency::IdempotencyKeyHeader;
#[cfg(feature = "multipart")]
#[cfg_attr(docsrs, doc(cfg(feature = "multipart")))]
pub use multipart::{detect_mime, FilePart, FileRule, FormPart, Multipart};
pub use negotiate::Accepts;
pub use pagination::{
    Collection, Cursor, CursorQuery, PageLinks, PageMeta, PageQuery, DEFAULT_PER_PAGE,
    INVALID_PAGE, MAX_CURSOR_BYTES, MAX_PER_PAGE,
};
pub use retry::{CallRetry, Retried};
#[cfg(feature = "validate")]
#[cfg_attr(docsrs, doc(cfg(feature = "validate")))]
pub use validate::{validation_error, Valid, ValidationRejection};
pub use violation::{
    validation_message_key, FieldViolation, ValidationMessages, CUSTOM_RULE, VALIDATION_FAILED,
};
