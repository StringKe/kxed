use crate::seaorm::sea_orm::sqlx::error::{DatabaseError, ErrorKind};
use crate::seaorm::sea_orm::{ConnAcquireErr, DbErr, RuntimeErr, SqlxError};
use crate::settings::SettingsError;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

#[test]
fn errors_map_to_their_status_and_code() {
    let cases = [
        (
            SettingsError::VersionConflict("billing".to_owned()),
            StatusCode::CONFLICT,
            "settings_version_conflict",
        ),
        (
            SettingsError::TooLarge("billing".to_owned()),
            StatusCode::UNPROCESSABLE_ENTITY,
            "settings_too_large",
        ),
        (
            SettingsError::NestedDecodeFailed {
                group: "reports".to_owned(),
                fields: vec!["limits".to_owned()],
            },
            StatusCode::UNPROCESSABLE_ENTITY,
            "settings_nested_decode_failed",
        ),
        (
            SettingsError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "settings_unavailable",
        ),
        (
            SettingsError::Indeterminate,
            StatusCode::GATEWAY_TIMEOUT,
            "settings_indeterminate",
        ),
        (
            SettingsError::Storage("save at 10.0.0.7 failed".to_owned()),
            StatusCode::INTERNAL_SERVER_ERROR,
            "settings_failed",
        ),
    ];
    for (error, status, code) in cases {
        let mapped = AppErr::from(error.clone());
        assert_eq!(
            (mapped.status(), mapped.code()),
            (status, Some(code)),
            "{error:?}"
        );
    }
    let storage = AppErr::from(SettingsError::Storage("save at 10.0.0.7 failed".to_owned()));
    assert_eq!(storage.to_string(), "internal error");
    assert_eq!(
        SettingsError::Unavailable.class(),
        FailureClass::NotExecuted
    );
    assert_eq!(
        SettingsError::Indeterminate.class(),
        FailureClass::Indeterminate
    );
    assert!(SettingsError::Indeterminate.may_have_executed());
    assert_eq!(
        SettingsError::VersionConflict("billing".to_owned()).class(),
        FailureClass::Settled
    );
    let nested = SettingsError::NestedDecodeFailed {
        group: "reports".to_owned(),
        fields: vec!["limits".to_owned(), "quota".to_owned()],
    };
    assert_eq!(nested.class(), FailureClass::Settled);
    let nested_app = AppErr::from(nested);
    assert!(nested_app.to_string().contains("limits"), "{nested_app}");
    assert!(nested_app.to_string().contains("quota"), "{nested_app}");
}

/// 服务端拒绝语句的错误码，SQLSTATE 40001 是序列化冲突。
#[derive(Debug)]
struct Rejected(&'static str);

impl fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("rejected")
    }
}

impl std::error::Error for Rejected {}

impl DatabaseError for Rejected {
    fn message(&self) -> &str {
        "rejected"
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0))
    }

    fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
        self
    }

    fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
        self
    }

    fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
        self
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

fn exec(error: SqlxError) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(Arc::new(error)))
}

/// 执行期断连的保存结果未知；取不到连接与被服务端拒绝的语句没有执行；读取断连可以重试。
#[test]
fn only_a_save_that_lost_its_connection_mid_statement_is_indeterminate() {
    let lost = || {
        exec(SqlxError::Io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "reset",
        )))
    };
    assert_eq!(
        SettingsError::write("settings update", &lost()),
        SettingsError::Indeterminate
    );
    assert_eq!(
        SettingsError::database("settings load", &lost()),
        SettingsError::Unavailable
    );
    let acquire = DbErr::ConnectionAcquire(ConnAcquireErr::Timeout);
    assert_eq!(
        SettingsError::write("settings update", &acquire),
        SettingsError::Unavailable
    );
    let serialization = exec(SqlxError::Database(Box::new(Rejected("40001"))));
    assert_eq!(
        SettingsError::write("settings update", &serialization),
        SettingsError::Unavailable
    );
    assert_eq!(
        SettingsError::Unavailable.class(),
        FailureClass::NotExecuted
    );
}
