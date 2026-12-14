//! handler 面向应用与 plugin 的上下文和错误类型。

mod call_failure;
mod context;
mod error;
mod extract;
mod guard;
mod idempotency;
mod multipart;
mod negotiate;
#[cfg(test)]
mod negotiate_tests;
mod pagination;
mod retry;
mod validate;
mod violation;

pub use call_failure::{call_failure_error_of, call_failure_status, CallFailure, FailureClass};
pub use context::{AfterWork, AppCtx, AppCtxAccess};
#[cfg(feature = "sea-orm")]
pub use error::database;
#[doc(hidden)]
pub use error::error_body;
pub use error::{
    apply_http_error_formatter, apply_scoped_http_error_formatter, resolve_operation_id,
    AfterSideEffect, AppErr, AppErrCode, AppErrOrigin, CommandExit, ErrorBody, ErrorFormatCtx,
    ErrorFormatter, ErrorSurface, FailureBody, OperationId, SharedErrorFormatter,
    SideEffectFailure, ViolationBody,
};
pub use extract::{Form, Json, Path, Query};
pub use guard::{Authenticated, Guard};
pub use idempotency::IdempotencyKeyHeader;
pub use multipart::{detect_mime, FilePart, FileRule, FormPart, Multipart};
pub use negotiate::Accepts;
pub use pagination::{
    Collection, Cursor, CursorQuery, DeadLetterPage, FilterMatch, FilterOp, PageLinks, PageMeta,
    PageQuery, SortDirection, DEFAULT_PER_PAGE, INVALID_PAGE, MAX_CURSOR_BYTES, MAX_PER_PAGE,
};
pub use retry::{CallRetry, Retried};
pub use validate::{input_violations, validation_error, Valid, ValidationRejection};
pub use violation::{
    validation_message_key, FieldViolation, ValidationMessages, CUSTOM_RULE, VALIDATION_FAILED,
};
