mod batch;

use super::{SqlCacheStore, active_condition, duration_ms, now_unix_ms, unavailable};
use crate::cache::CacheError;
use sea_orm::sea_query::{Alias, Asterisk, Condition, Expr, ExprTrait, OnConflict, Order, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use std::time::Duration;

impl SqlCacheStore {
    fn sorted_key(&self, key: &str) -> String {
        format!("{}:z:{key}", self.storage_key(""))
    }

    async fn purge_and_lookup_expires_at(
        tx: &DatabaseTransaction,
        sorted_table: &str,
        set_key: &str,
        now: i64,
    ) -> Result<Option<i64>, CacheError> {
        let purge = Query::delete()
            .from_table(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(
                Condition::all()
                    .add(Expr::col(Alias::new("expires_at")).is_not_null())
                    .add(Expr::col(Alias::new("expires_at")).lte(now)),
            )
            .to_owned();
        tx.execute(&purge).await.map_err(unavailable)?;

        let select_expiry = Query::select()
            .column(Alias::new("expires_at"))
            .from(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(
                Condition::all()
                    .add(Expr::col(Alias::new("expires_at")).is_not_null())
                    .add(Expr::col(Alias::new("expires_at")).gt(now)),
            )
            .limit(1)
            .to_owned();
        let Some(row) = tx.query_one(&select_expiry).await.map_err(unavailable)? else {
            return Ok(None);
        };
        row.try_get::<Option<i64>>("", "expires_at")
            .map_err(unavailable)
    }

    pub(crate) async fn sorted_add(
        &self,
        key: &str,
        member: &str,
        score: i64,
    ) -> Result<(), CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let sorted_table = &self.tables().sorted_sets;
        let tx = self.database().begin().await.map_err(unavailable)?;
        let set_expires_at =
            Self::purge_and_lookup_expires_at(&tx, sorted_table, &set_key, now).await?;
        let insert = Query::insert()
            .into_table(Alias::new(sorted_table))
            .columns([
                Alias::new("set_key"),
                Alias::new("member"),
                Alias::new("score"),
                Alias::new("expires_at"),
            ])
            .values_panic([
                set_key.into(),
                member.into(),
                score.into(),
                set_expires_at.into(),
            ])
            .on_conflict(
                OnConflict::columns([Alias::new("set_key"), Alias::new("member")])
                    .update_column(Alias::new("score"))
                    .to_owned(),
            )
            .to_owned();
        tx.execute(&insert).await.map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(())
    }

    pub(crate) async fn sorted_incr(
        &self,
        key: &str,
        member: &str,
        delta: i64,
    ) -> Result<i64, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let sorted_table = &self.tables().sorted_sets;
        let tx = self.database().begin().await.map_err(unavailable)?;
        let set_expires_at =
            Self::purge_and_lookup_expires_at(&tx, sorted_table, &set_key, now).await?;

        let select = Query::select()
            .column(Alias::new("score"))
            .from(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key.clone()))
            .and_where(Expr::col(Alias::new("member")).eq(member))
            .to_owned();
        let current = match tx.query_one(&select).await.map_err(unavailable)? {
            Some(row) => row.try_get::<i64>("", "score").map_err(unavailable)?,
            None => 0,
        };
        let next = current.checked_add(delta).ok_or(CacheError::NotACounter)?;
        let insert = Query::insert()
            .into_table(Alias::new(sorted_table))
            .columns([
                Alias::new("set_key"),
                Alias::new("member"),
                Alias::new("score"),
                Alias::new("expires_at"),
            ])
            .values_panic([
                set_key.into(),
                member.into(),
                next.into(),
                set_expires_at.into(),
            ])
            .on_conflict(
                OnConflict::columns([Alias::new("set_key"), Alias::new("member")])
                    .update_column(Alias::new("score"))
                    .to_owned(),
            )
            .to_owned();
        tx.execute(&insert).await.map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(next)
    }

    pub(crate) async fn sorted_top(
        &self,
        key: &str,
        n: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        if n == 0 {
            return Ok(Vec::new());
        }
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let select = Query::select()
            .columns([Alias::new("member"), Alias::new("score")])
            .from(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(active_condition(now))
            .order_by(Alias::new("score"), Order::Desc)
            .order_by(Alias::new("member"), Order::Asc)
            .limit(u64::try_from(n).unwrap_or(u64::MAX))
            .to_owned();
        let rows = self
            .database()
            .query_all(&select)
            .await
            .map_err(unavailable)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let member: String = row.try_get("", "member").map_err(unavailable)?;
            let score: i64 = row.try_get("", "score").map_err(unavailable)?;
            out.push((member, score));
        }
        Ok(out)
    }

    pub(crate) async fn sorted_rank(
        &self,
        key: &str,
        member: &str,
    ) -> Result<Option<usize>, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let select = Query::select()
            .column(Alias::new("member"))
            .from(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(active_condition(now))
            .order_by(Alias::new("score"), Order::Desc)
            .order_by(Alias::new("member"), Order::Asc)
            .to_owned();
        let rows = self
            .database()
            .query_all(&select)
            .await
            .map_err(unavailable)?;
        for (index, row) in rows.into_iter().enumerate() {
            let candidate: String = row.try_get("", "member").map_err(unavailable)?;
            if candidate == member {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    pub(crate) async fn sorted_score(
        &self,
        key: &str,
        member: &str,
    ) -> Result<Option<i64>, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let select = Query::select()
            .column(Alias::new("score"))
            .from(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .and_where(Expr::col(Alias::new("member")).eq(member))
            .cond_where(active_condition(now))
            .to_owned();
        let Some(row) = self
            .database()
            .query_one(&select)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        row.try_get::<i64>("", "score")
            .map(Some)
            .map_err(unavailable)
    }

    pub(crate) async fn sorted_remove(&self, key: &str, member: &str) -> Result<bool, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let delete = Query::delete()
            .from_table(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .and_where(Expr::col(Alias::new("member")).eq(member))
            .cond_where(active_condition(now))
            .to_owned();
        let result = self
            .database()
            .execute(&delete)
            .await
            .map_err(unavailable)?;
        Ok(result.rows_affected() > 0)
    }

    pub(crate) async fn sorted_expire(&self, key: &str, ttl: Duration) -> Result<bool, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let expires_at = now.saturating_add(duration_ms(ttl));
        let update = Query::update()
            .table(Alias::new(&self.tables().sorted_sets))
            .value(Alias::new("expires_at"), expires_at)
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(active_condition(now))
            .to_owned();
        let result = self
            .database()
            .execute(&update)
            .await
            .map_err(unavailable)?;
        Ok(result.rows_affected() > 0)
    }

    pub(crate) async fn sorted_clear(&self, key: &str) -> Result<(), CacheError> {
        let delete = Query::delete()
            .from_table(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(self.sorted_key(key)))
            .to_owned();
        self.database()
            .execute(&delete)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    pub(crate) async fn sorted_len(&self, key: &str) -> Result<u64, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let select = Query::select()
            .expr_as(Expr::col(Asterisk).count(), Alias::new("cnt"))
            .from(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(active_condition(now))
            .to_owned();
        let Some(row) = self
            .database()
            .query_one(&select)
            .await
            .map_err(unavailable)?
        else {
            return Ok(0);
        };
        let cnt: i64 = row.try_get("", "cnt").map_err(unavailable)?;
        Ok(u64::try_from(cnt).unwrap_or(0))
    }
}
