//! `db rekey`：轮换 `app.key` 时，把需由 `app.previous_keys` 解密的 `Encrypted` 列用当前主密钥重加密。

use crate::seaorm::{AppCtxDatabase, DatabaseCapability, SeaOrmPlugin};
use kxed_core::command::{Command, Output, Record};
use kxed_core::crypto::{AppConfig, AppCtxCrypto, Crypto};
use kxed_core::{AppCtx, AppErr, StatusCode};
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Order, Query, SelectStatement};
use sea_orm::{ConnectionTrait, DbErr, QueryResult, Value};

/// 表可以很大，按主键游标分页，一次只读一页。
const PAGE_ROWS: u64 = 500;

#[derive(Command)]
#[command(
    name = "db rekey",
    owners = [SeaOrmPlugin],
    destructive,
    about = "Re-encrypt an Encrypted column under the current app.key after a key rotation",
    long_about = "Run it after every process has restarted with the new app.key and still has the old key in app.previous_keys. Values only an old key can open are decrypted and sealed again under the current key with the same purpose; each write only lands when the row still holds the value that was read, and running it again rewrites nothing. Once it reports unreadable 0, no value in the column depends on the old key and the old key can be removed; the #[audit(history)] change log keeps only the name of an Encrypted column, so it holds no sealed value to rewrite. The purpose defaults to <ENTITY>.<COLUMN>; pass --purpose when the column was sealed under another name."
)]
pub struct DbRekey {
    #[arg(value_name = "ENTITY", help = "Table that holds the column")]
    entity: String,
    #[arg(value_name = "COLUMN", help = "Column written with Encrypted::seal")]
    column: String,
    #[arg(
        long,
        value_name = "PURPOSE",
        help = "Purpose the values were sealed with; defaults to <ENTITY>.<COLUMN>"
    )]
    purpose: Option<String>,
    #[arg(
        long,
        value_name = "COLUMN",
        default = "id",
        help = "Primary key column the pages walk in order"
    )]
    key: String,
    #[arg(help = "Scan encrypted values and report counts without updating any rows")]
    dry_run: bool,
}

impl Command for DbRekey {
    /// 表或列写错在确认提示之前报出，不让运维对一条注定失败的命令答 `y`。
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        DatabaseCapability::require_shared(ctx)?;
        ctx.crypto()?;
        let probe = self.page(None).limit(1).to_owned();
        ctx.db()?.query_all(&probe).await.map_err(|error| {
            crate::seaorm::connection::cause::warn("db rekey cannot read the column", &error);
            AppErr::unprocessable(format!(
                "cannot read {}.{} ordered by {}; check the table, column and --key names",
                self.entity, self.column, self.key
            ))
        })?;
        Ok(())
    }

    async fn target(&mut self, _ctx: &AppCtx) -> Result<Option<String>, AppErr> {
        Ok(Some(format!(
            "{}.{} with purpose \"{}\"",
            self.entity,
            self.column,
            self.purpose()
        )))
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let db = ctx.db()?;
        let keys = Keys::of(ctx)?;
        let purpose = self.purpose();
        let (mut rekeyed, mut up_to_date, mut unreadable) = (0_u64, 0_u64, 0_u64);
        let mut after = None;
        loop {
            let rows = db
                .query_all(&self.page(after.take()))
                .await
                .map_err(failed)?;
            let Some(last) = rows.last() else {
                break;
            };
            after = Some(key_value(last, &self.key).map_err(failed)?);
            for row in &rows {
                let sealed: String = row.try_get("", &self.column).map_err(failed)?;
                if keys.current.decrypt(&purpose, &sealed).is_ok() {
                    up_to_date += 1;
                    continue;
                }
                let Ok(plaintext) = keys.all.decrypt(&purpose, &sealed) else {
                    unreadable += 1;
                    continue;
                };
                if self.dry_run {
                    rekeyed += 1;
                    continue;
                }
                let fresh = keys.all.encrypt(&purpose, &plaintext)?;
                let key = key_value(row, &self.key).map_err(failed)?;
                let write = Query::update()
                    .table(Alias::new(&self.entity))
                    .value(Alias::new(&self.column), fresh)
                    .and_where(Expr::col(Alias::new(&self.key)).eq(key))
                    .and_where(Expr::col(Alias::new(&self.column)).eq(sealed))
                    .to_owned();
                rekeyed += db.execute(&write).await.map_err(failed)?.rows_affected();
            }
        }
        if self.dry_run {
            return Ok(Record::new()
                .field("dry_run", true)
                .field("would_rekey", rekeyed)
                .field("up_to_date", up_to_date)
                .field("unreadable", unreadable)
                .note("dry-run: no rows were updated")
                .into());
        }
        Ok(Record::new()
            .field("rekeyed", rekeyed)
            .field("unreadable", unreadable)
            .into())
    }
}

impl DbRekey {
    fn purpose(&self) -> String {
        self.purpose
            .clone()
            .unwrap_or_else(|| format!("{}.{}", self.entity, self.column))
    }

    fn page(&self, after: Option<Value>) -> SelectStatement {
        let key = Alias::new(&self.key);
        let column = Alias::new(&self.column);
        let mut select = Query::select();
        select
            .column(key.clone())
            .column(column.clone())
            .from(Alias::new(&self.entity))
            .and_where(Expr::col(column).is_not_null())
            .order_by(key.clone(), Order::Asc)
            .limit(PAGE_ROWS);
        if let Some(after) = after {
            select.and_where(Expr::col(key).gt(after));
        }
        select
    }
}

/// `current` 仅含当前 `app.key` 以跳过最新密文，`all` 含 `app.previous_keys` 以解密待轮换密文。
struct Keys {
    current: Crypto,
    all: Crypto,
}

impl Keys {
    fn of(ctx: &AppCtx) -> Result<Self, AppErr> {
        let all = ctx.crypto()?;
        let config = ctx.config::<AppConfig>().map_err(AppErr::internal)?;
        let current = config
            .keys()
            .next()
            .cloned()
            .map(Crypto::new)
            .ok_or_else(|| AppErr::wiring("app.key is not configured"))?;
        Ok(Self { current, all })
    }
}

/// 主键按常见列类型依次尝试，游标与写回都用库里读出的同一种类型绑定。
fn key_value(row: &QueryResult, key: &str) -> Result<Value, DbErr> {
    if let Ok(id) = row.try_get::<i64>("", key) {
        return Ok(id.into());
    }
    if let Ok(id) = row.try_get::<i32>("", key) {
        return Ok(id.into());
    }
    if let Ok(id) = row.try_get::<Uuid>("", key) {
        return Ok(id.into());
    }
    row.try_get::<String>("", key).map(Value::from)
}

/// `DbErr` 的 Display 可能带连接串，原因按 `cause::warn` 的口径只进日志。
fn failed(error: DbErr) -> AppErr {
    crate::seaorm::connection::cause::warn("db rekey failed", &error);
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "db rekey failed; see the log for the cause",
    )
}
