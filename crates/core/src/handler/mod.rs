//! handler 面向应用与 plugin 的上下文和错误类型。

mod call_failure;
#[cfg(test)]
mod call_failure_tests;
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

pub use call_failure::{CallFailure, FailureClass, call_failure_error_of, call_failure_status};
pub use context::{AfterWork, AppCtx, AppCtxAccess};
#[cfg(feature = "sea-orm")]
pub use error::database;
#[doc(hidden)]
pub use error::error_body;
pub use error::{
    AfterSideEffect, AppErr, AppErrCode, AppErrOrigin, CommandExit, ErrorBody, ErrorFormatCtx,
    ErrorFormatter, ErrorSurface, FailureBody, OperationId, SharedErrorFormatter,
    SideEffectFailure, ViolationBody, apply_http_error_formatter,
    apply_scoped_http_error_formatter, resolve_operation_id,
};
pub use extract::{Form, Json, Path, Query};
pub use guard::{Authenticated, Guard};
pub use idempotency::IdempotencyKeyHeader;
pub use multipart::{FilePart, FileRule, FormPart, Multipart, MultipartError, detect_mime};
pub use negotiate::Accepts;
pub use pagination::{
    Collection, Cursor, CursorQuery, DEFAULT_PER_PAGE, DeadLetterPage, FilterMatch, FilterOp,
    INVALID_PAGE, MAX_CURSOR_BYTES, MAX_PER_PAGE, PageLinks, PageMeta, PageQuery, SortDirection,
};
pub use retry::{CallRetry, Retried};
pub use validate::{Valid, ValidationRejection, input_violations, validation_error};
pub use violation::{
    CUSTOM_RULE, FieldViolation, VALIDATION_FAILED, ValidationMessages, validation_message_key,
};
