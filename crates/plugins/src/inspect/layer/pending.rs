//! 一个请求 span 存活期间累积的摘要，span 关闭时变成一条 `InspectedRequest`。

use super::{RESPONSE_TARGET, SQLX_QUERY_TARGET, STATEMENT_TARGET};
use crate::inspect::shape::{statement_shape, Dialect};
use crate::inspect::store::{InspectedLog, InspectedRequest, InspectedStatement};
use std::fmt::{Debug, Write as _};
use std::time::{Duration, SystemTime};
use tracing::field::{Field, Visit};
use tracing::{Event, Level};

const MAX_STATEMENT_SHAPES: usize = 32;
const MAX_LOGS: usize = 16;
const MAX_LOG_BYTES: usize = 512;
const MAX_LABEL_BYTES: usize = 256;

pub(super) struct Pending {
    request: InspectedRequest,
    responded: bool,
}

impl Pending {
    pub(super) fn new(started_at: SystemTime) -> Self {
        Self {
            request: InspectedRequest {
                id: 0,
                request_id: String::new(),
                method: String::new(),
                route: String::new(),
                status: 0,
                started_at,
                elapsed: Duration::ZERO,
                statement_count: 0,
                statement_elapsed: Duration::ZERO,
                statements: Vec::new(),
                logs: Vec::new(),
                logs_omitted: 0,
            },
            responded: false,
        }
    }

    /// 只有业务请求会写响应事件：探针、`/metrics` 与运维端口上的请求没有它，不进缓冲；没等到响应头就被取消的请求同样不记。
    pub(super) fn finish(self) -> Option<InspectedRequest> {
        self.responded.then_some(self.request)
    }

    pub(super) fn observe(&mut self, event: &Event<'_>) {
        let metadata = event.metadata();
        let level = *metadata.level();
        if level <= Level::WARN {
            self.log(event);
        } else if level == Level::TRACE && metadata.target() == RESPONSE_TARGET {
            let mut response = Response::default();
            event.record(&mut response);
            self.request.status = response.status;
            self.request.elapsed = response.elapsed;
            self.responded = true;
        } else if level == Level::TRACE && metadata.target() == STATEMENT_TARGET {
            let mut statement = Statement::default();
            event.record(&mut statement);
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: Statement) {
        self.request.statement_count += 1;
        self.request.statement_elapsed += statement.elapsed;
        let sql = statement_shape(&statement.sql, statement.dialect);
        let shapes = &mut self.request.statements;
        let at = match shapes.iter().position(|shape| shape.sql == sql) {
            Some(at) => at,
            None if shapes.len() < MAX_STATEMENT_SHAPES => {
                shapes.push(InspectedStatement {
                    sql,
                    count: 0,
                    elapsed: Duration::ZERO,
                    failures: 0,
                });
                shapes.len() - 1
            }
            None => return,
        };
        let shape = &mut shapes[at];
        shape.count += 1;
        shape.elapsed += statement.elapsed;
        shape.failures += u64::from(statement.failed);
    }

    fn log(&mut self, event: &Event<'_>) {
        if self.request.logs.len() >= MAX_LOGS {
            self.request.logs_omitted += 1;
            return;
        }
        let metadata = event.metadata();
        let mut message = Message {
            sql: metadata.target() == SQLX_QUERY_TARGET,
            ..Message::default()
        };
        event.record(&mut message);
        self.request.logs.push(InspectedLog {
            level: metadata.level().to_string(),
            target: bounded(metadata.target().to_owned(), MAX_LABEL_BYTES),
            message: bounded(message.text + &message.fields, MAX_LOG_BYTES),
        });
    }
}

/// `http.request` span 的 `request_id`、`method` 与 `route`；`route` 是匹配到的路由模板，不是请求路径。
impl Visit for Pending {
    fn record_str(&mut self, field: &Field, value: &str) {
        let slot = match field.name() {
            "request_id" => &mut self.request.request_id,
            "method" => &mut self.request.method,
            "route" => &mut self.request.route,
            _ => return,
        };
        *slot = bounded(value.to_owned(), MAX_LABEL_BYTES);
    }

    fn record_debug(&mut self, _: &Field, _: &dyn Debug) {}
}

#[derive(Default)]
struct Response {
    status: u16,
    elapsed: Duration,
}

impl Visit for Response {
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "status" {
            self.status = u16::try_from(value).unwrap_or_default();
        }
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if field.name() == "elapsed_ms" {
            self.elapsed = milliseconds(value);
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn Debug) {}
}

struct Statement {
    sql: String,
    dialect: Dialect,
    elapsed: Duration,
    failed: bool,
}

impl Default for Statement {
    fn default() -> Self {
        Self {
            sql: String::new(),
            dialect: Dialect::Unknown,
            elapsed: Duration::ZERO,
            failed: false,
        }
    }
}

impl Visit for Statement {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "sql" => value.clone_into(&mut self.sql),
            "backend" => self.dialect = Dialect::of(value),
            _ => {}
        }
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if field.name() == "elapsed_ms" {
            self.elapsed = milliseconds(value);
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        if field.name() == "failed" {
            self.failed = value;
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn Debug) {}
}

/// 日志正文在前，其余字段以 ` name=value` 接在后面，与文本日志一行的读法相同。
/// `sql` 标记 sqlx 的语句日志：它的 SQL 字段与 seaorm 语句一样只记形状，事件不带方言，按 `Unknown` 整形。
#[derive(Default)]
struct Message {
    text: String,
    fields: String,
    sql: bool,
}

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        match field.name() {
            "message" => _ = write!(self.text, "{value:?}"),
            _ if self.fields.len() > MAX_LOG_BYTES => {}
            name @ ("summary" | "db.statement") if self.sql => {
                let shape = statement_shape(&format!("{value:?}"), Dialect::Unknown);
                _ = write!(self.fields, " {name}={shape}");
            }
            name => _ = write!(self.fields, " {name}={value:?}"),
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_debug(field, &format_args!("{value}"));
    }
}

/// 事件里的毫秒带小数，按纳秒取整还原，同一时长写出再读回不因浮点误差差 1 纳秒。
fn milliseconds(value: f64) -> Duration {
    match value.is_finite() && value >= 0.0 {
        true => Duration::from_nanos((value * 1_000_000.0).round() as u64),
        false => Duration::ZERO,
    }
}

fn bounded(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}
