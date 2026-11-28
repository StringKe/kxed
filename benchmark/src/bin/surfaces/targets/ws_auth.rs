use super::support::{config, payload, text, WsMessage, WsSocket, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::app::AppCtxAccess as _;
use kxed::audit::ActorIdKind;
use kxed::config::ExposeSecret as _;
use kxed::identity::Identity;
use kxed::net::{Ws, WsFrame};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, SqlAuthStore, StoredAuthSession, UnavailableCause,
};
use kxed::{App, AppErr};
use sea_orm::sqlx::sqlite::SqliteJournalMode;
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const PAYLOAD_BYTES: usize = 64;
const ROLE: &str = "operator";
const REVALIDATE: Duration = Duration::from_secs(1);
const ACCOUNTS: &str = "CREATE TABLE s28_accounts (id TEXT PRIMARY KEY, disabled INTEGER NOT NULL)";

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

struct Operators;

impl GuardAccess for Operators {
    async fn grants(&self, _: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only([ROLE])?)
    }
}

/// 账户有效性读 SQLite 里的账户行，与 `with_accounts()` 的账户表同形：每次复查一条按主键的 SELECT。
struct AccountRows(DatabaseConnection);

impl AuthSessionValidator for AccountRows {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let select = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "SELECT disabled FROM s28_accounts WHERE id = ?",
            [session.principal.subject.clone().into()],
        );
        let row = self.0.query_one_raw(select).await.map_err(|error| {
            AuthError::unavailable_detailed(UnavailableCause::StoreQuery, error)
        })?;
        Ok(row.is_some_and(|row| {
            row.try_get::<i64>("", "disabled")
                .is_ok_and(|flag| flag == 0)
        }))
    }
}

/// 复查路径上的数据库语句数：按语句首个关键字分成读与写，折算成每条消息的次数。
#[derive(Default)]
struct Statements {
    selects: AtomicU64,
    writes: AtomicU64,
    frames: AtomicU64,
    first: OnceLock<(u64, u64)>,
}

impl Statements {
    fn count(&self, sql: &str) {
        let counter = match sql.split_whitespace().next() {
            Some(word) if word.eq_ignore_ascii_case("select") => &self.selects,
            _ => &self.writes,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// 第一帧发出时记下基数，建表、签发 token 之前的语句不计入每条消息。
    fn frame(&self) {
        self.first.get_or_init(|| {
            (
                self.selects.load(Ordering::Relaxed),
                self.writes.load(Ordering::Relaxed),
            )
        });
        self.frames.fetch_add(1, Ordering::Relaxed);
    }

    fn report(&self) -> BTreeMap<String, f64> {
        let (selects, writes) = self.first.get().copied().unwrap_or_default();
        let frames = self.frames.load(Ordering::Relaxed).max(1) as f64;
        let per_message =
            |now: &AtomicU64, base: u64| (now.load(Ordering::Relaxed) - base) as f64 / frames;
        BTreeMap::from([
            (
                "selects_per_message".to_owned(),
                per_message(&self.selects, selects),
            ),
            (
                "writes_per_message".to_owned(),
                per_message(&self.writes, writes),
            ),
        ])
    }
}

/// 每帧经 `require_role` 复查认证记录后回显：kxed 是进程内认证存储，sqlite 是 `SqlAuthStore` 加账户行 validator，paced 是 sqlite 加 `revalidate_every(1s)`，plain 不装鉴权、直接回显，作同轮的无鉴权对照。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let paced = mode == "paced";
    let statements = Arc::new(Statements::default());
    let mut app = App::new().config(config(&[])?);
    let mut stored = None;
    match mode.as_str() {
        "kxed" => {
            let auth = AuthPlugin::new()
                .with_store(MemoryAuthStore::new(64).map_err(text)?, Active)
                .with_access(Operators);
            app = app.plugin(auth);
        }
        "sqlite" | "paced" => {
            let (auth, database, directory) = sqlite_auth(&statements).await?;
            app = app.plugin(auth);
            stored = Some((database, directory));
        }
        "plain" => {}
        other => return Err(format!("S28 has no mode {other}")),
    }
    let authenticated = mode != "plain";
    let running = app
        .ws("/ws", move |ws| echo(ws, authenticated, paced))
        .start()
        .await
        .map_err(text)?;
    let addr = running.ws_addr().ok_or("WebSocket listener is disabled")?;
    let guards = running.state::<AuthGuards>();
    let database = stored.as_ref().map(|(database, _)| database.clone());
    let (issued, counted) = (Arc::new(AtomicU64::new(0)), statements.clone());
    let stop: StopFuture = Box::pin(async move {
        let stopped = running.shutdown().await.map_err(text);
        if let Some((database, _)) = &stored {
            let _ = database.close_by_ref().await;
        }
        stopped
    });
    Ok(Target::new(
        move || {
            let (guards, database) = (guards.clone(), database.clone());
            let (index, statements) = (issued.fetch_add(1, Ordering::Relaxed), counted.clone());
            Box::pin(async move {
                let headers = match guards {
                    Some(guards) => bearer(&guards, index, database.as_ref()).await?,
                    None => String::new(),
                };
                Ok(Box::new(Echo {
                    socket: WsSocket::connect_with(addr, "/ws", &headers).await?,
                    sequence: 0,
                    statements,
                }) as Box<dyn Client>)
            })
        },
        stop,
    )
    .with_extras(move || statements.report()))
}

async fn sqlite_auth(
    statements: &Arc<Statements>,
) -> Result<(AuthPlugin, DatabaseConnection, tempfile::TempDir), String> {
    let directory = tempfile::tempdir().map_err(text)?;
    let file = directory.path().join("auth.db");
    let mut options = ConnectOptions::new(format!("sqlite:{}?mode=rwc", file.display()));
    options.max_connections(8).sqlx_logging(false);
    options.map_sqlx_sqlite_opts(|sqlite| {
        sqlite
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(IO_LIMIT)
    });
    let mut database = Database::connect(options).await.map_err(text)?;
    let counter = statements.clone();
    database.set_metric_callback(move |info| counter.count(&info.statement.sql));
    database.execute_unprepared(ACCOUNTS).await.map_err(text)?;
    SqlAuthStore::migrate(&database, ActorIdKind::BigInt)
        .await
        .map_err(text)?;
    let store = SqlAuthStore::new(database.clone(), "s28")
        .await
        .map_err(text)?;
    let auth = AuthPlugin::new()
        .with_store(store, AccountRows(database.clone()))
        .with_access(Operators);
    Ok((auth, database, directory))
}

/// 每条连接用自己的账户签发一个全能力 token：空 abilities 的 token 没有角色，`*` 才取到 `Operators` 给出的 grants；
/// 审计 actor id 缺省是 BigInt，subject 因此取数字。
async fn bearer(
    guards: &AuthGuards,
    index: u64,
    accounts: Option<&DatabaseConnection>,
) -> Result<String, String> {
    let subject = (1000 + index).to_string();
    if let Some(accounts) = accounts {
        let insert = Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO s28_accounts (id, disabled) VALUES (?, 0)",
            [subject.clone().into()],
        );
        accounts.execute_raw(insert).await.map_err(text)?;
    }
    let sessions = guards.get("user").ok_or("default auth guard is missing")?;
    let options = LoginOptions {
        abilities: vec!["*".to_owned()],
        ..LoginOptions::default()
    };
    let issued = sessions
        .issue_token(AuthPrincipal::new(subject), options)
        .await
        .map_err(text)?;
    Ok(format!(
        "Authorization: Bearer {}\r\n",
        issued.token.expose_secret()
    ))
}

async fn echo(mut ws: Ws, authenticated: bool, paced: bool) -> Result<(), AppErr> {
    if paced {
        ws.revalidate_every(REVALIDATE);
    }
    while let Some(frame) = ws.recv().await? {
        let WsFrame::Binary(bytes) = frame else {
            return Err(AppErr::bad_request("S28 expects binary frames"));
        };
        if authenticated {
            ws.require_role(ROLE).await?;
        }
        if ws.send_bytes(bytes).is_err() {
            break;
        }
    }
    Ok(())
}

struct Echo {
    socket: WsSocket,
    sequence: u64,
    statements: Arc<Statements>,
}

impl Client for Echo {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            self.statements.frame();
            let request = payload(self.sequence, PAYLOAD_BYTES);
            let exchange = async {
                self.socket.send_binary(&request).await?;
                self.socket.recv().await
            };
            let response = tokio::time::timeout(IO_LIMIT, exchange)
                .await
                .map_err(|_| "echo timed out".to_string())??;
            match response {
                WsMessage::Binary(bytes) if bytes == request => Ok(Outcome::Accepted),
                WsMessage::Binary(_) => {
                    Err(format!("echo {} returned a different frame", self.sequence))
                }
                WsMessage::Text(_) => Err(format!("echo {} returned a text frame", self.sequence)),
            }
        })
    }
}
