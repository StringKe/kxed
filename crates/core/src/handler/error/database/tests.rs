use super::*;
use sea_orm::ConnAcquireErr;
use std::borrow::Cow;
use std::sync::Arc;

#[derive(Debug)]
struct Fake {
    code: Option<&'static str>,
    text: &'static str,
    constraint: Option<bool>,
}

impl fmt::Display for Fake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.text)
    }
}

impl std::error::Error for Fake {}

impl DatabaseError for Fake {
    fn message(&self) -> &str {
        self.text
    }

    fn code(&self) -> Option<Cow<'_, str>> {
        self.code.map(Cow::Borrowed)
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
        match self.constraint {
            Some(true) => ErrorKind::UniqueViolation,
            Some(false) => ErrorKind::ForeignKeyViolation,
            None => ErrorKind::Other,
        }
    }
}

fn coded(code: &'static str, text: &'static str) -> DbErr {
    query(SqlxError::Database(Box::new(Fake {
        code: Some(code),
        text,
        constraint: None,
    })))
}

fn query(error: SqlxError) -> DbErr {
    DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
}

fn violation(unique: bool) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(Arc::new(SqlxError::Database(
        Box::new(Fake {
            code: Some("23505"),
            text: "duplicate",
            constraint: Some(unique),
        }),
    ))))
}

#[test]
fn every_kind_maps_to_one_status_code_and_class() {
    let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
    let cases = [
        (
            coded("40001", "could not serialize"),
            503,
            "database_busy",
            FailureClass::NotExecuted,
        ),
        (
            coded("08006", "connection failure"),
            503,
            "database_unavailable",
            FailureClass::NotExecuted,
        ),
        (
            coded("HY000", "1205 (HY000): Lock wait timeout exceeded"),
            503,
            "database_busy",
            FailureClass::NotExecuted,
        ),
        (
            coded("HY000", "4031 (HY000): idle timeout"),
            503,
            "database_unavailable",
            FailureClass::NotExecuted,
        ),
        (
            coded("5", "database is locked"),
            503,
            "database_busy",
            FailureClass::NotExecuted,
        ),
        (
            coded("517", "database is busy"),
            503,
            "database_busy",
            FailureClass::NotExecuted,
        ),
        (
            DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
            503,
            "database_unavailable",
            FailureClass::NotExecuted,
        ),
        (
            query(SqlxError::Io(reset)),
            504,
            "database_connection_lost",
            FailureClass::Indeterminate,
        ),
        (
            violation(true),
            409,
            "database_unique_violation",
            FailureClass::Settled,
        ),
        (
            violation(false),
            409,
            "database_foreign_key_violation",
            FailureClass::Settled,
        ),
        (
            DbErr::RecordNotFound("row".into()),
            404,
            "not_found",
            FailureClass::Settled,
        ),
        (
            DbErr::RecordNotUpdated,
            404,
            "not_found",
            FailureClass::Settled,
        ),
        (
            coded("P0001", "1205: raised by a trigger"),
            500,
            "database_failed",
            FailureClass::Indeterminate,
        ),
        (
            coded("42601", "1 (x): syntax error"),
            500,
            "database_failed",
            FailureClass::Indeterminate,
        ),
        (
            DbErr::Exec(RuntimeErr::Internal("bad".into())),
            500,
            "database_failed",
            FailureClass::Indeterminate,
        ),
        (
            DbErr::BackendNotSupported {
                db: "MySql",
                ctx: "INSERT RETURNING",
            },
            500,
            "database_backend_unsupported",
            FailureClass::Settled,
        ),
    ];
    for (error, status, code, class) in cases {
        let label = format!("{error:?}");
        let app = AppErr::from(error);
        assert_eq!(app.status().as_u16(), status, "{label}");
        assert_eq!(app.code(), Some(code), "{label}");
        assert_eq!(CallFailure::class(&app), class, "{label}");
        assert_eq!(
            app.may_have_executed(),
            class == FailureClass::Indeterminate,
            "{label}"
        );
    }
}

/// `DbErr` 原文可能带连接串与 SQL，未归类的错误响应体只给固定文案。
#[test]
fn an_unclassified_error_hides_the_database_text() {
    let app = AppErr::from(DbErr::Custom("postgres://user:secret@db/app".into()));
    assert_eq!(app.to_string(), "internal error");
    assert_eq!(app.code(), Some("database_failed"));
}

/// `Plugin::start` 里直接 `?` 的迁移错误同样只带类别与错误码。
#[test]
fn a_plugin_error_from_a_database_error_hides_the_database_text() {
    use crate::plugin::PluginError;
    let missing = coded("42P01", "relation \"secret_table\" does not exist");
    let text = PluginError::from(missing).to_string();
    assert!(text.contains("code=42P01"), "{text}");
    assert!(!text.contains("secret_table"), "{text}");
    let custom = DbErr::Custom("postgres://user:secret@db".into());
    let text = PluginError::from(custom).to_string();
    assert!(!text.contains("secret"), "{text}");
}

#[test]
fn causes_read_the_code_without_driver_types() {
    let cause = ErrorCause::of(&coded("261", "busy recovery"));
    assert_eq!(
        (cause.kind, cause.code.as_deref()),
        ("database", Some("261"))
    );
    assert_eq!((cause.transient, cause.connection), (true, false));
    let cause = ErrorCause::of(&coded("57P01", "terminating connection"));
    assert_eq!((cause.transient, cause.connection), (false, true));
    let cause = ErrorCause::of(&DbErr::Conn(RuntimeErr::Internal("refused".into())));
    assert_eq!((cause.kind, cause.connection), ("internal", true));
}
