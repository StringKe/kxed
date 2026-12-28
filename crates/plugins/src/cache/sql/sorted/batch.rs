use super::super::{SqlCacheStore, active_condition, duration_ms, now_unix_ms, unavailable};
use crate::cache::CacheError;
use sea_orm::sea_query::{Alias, Asterisk, Condition, Expr, ExprTrait, OnConflict, Order, Query};
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::collections::HashMap;
use std::time::Duration;

impl SqlCacheStore {
    pub(crate) async fn sorted_range(
        &self,
        key: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<(String, i64)>, CacheError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Ok(offset_u64) = u64::try_from(offset) else {
            return Ok(Vec::new());
        };
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let select = Query::select()
            .columns([Alias::new("member"), Alias::new("score")])
            .from(Alias::new(&self.tables().sorted_sets))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(active_condition(now))
            .order_by(Alias::new("score"), Order::Desc)
            .order_by(Alias::new("member"), Order::Asc)
            .limit(u64::try_from(limit).unwrap_or(u64::MAX))
            .offset(offset_u64)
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

    pub(crate) async fn sorted_add_many(
        &self,
        key: &str,
        entries: &[(String, i64)],
    ) -> Result<(), CacheError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut dedup: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
        for (member, score) in entries {
            dedup.insert(member.as_str(), *score);
        }
        let items: Vec<(&str, i64)> = dedup.into_iter().collect();

        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let sorted_table = &self.tables().sorted_sets;
        let tx = self.database().begin().await.map_err(unavailable)?;
        let set_expires_at =
            Self::purge_and_lookup_expires_at(&tx, sorted_table, &set_key, now).await?;
        for chunk in items.chunks(200) {
            let mut insert = Query::insert();
            insert.into_table(Alias::new(sorted_table)).columns([
                Alias::new("set_key"),
                Alias::new("member"),
                Alias::new("score"),
                Alias::new("expires_at"),
            ]);
            for &(member, score) in chunk {
                insert.values_panic([
                    set_key.clone().into(),
                    member.into(),
                    score.into(),
                    set_expires_at.into(),
                ]);
            }
            insert.on_conflict(
                OnConflict::columns([Alias::new("set_key"), Alias::new("member")])
                    .update_column(Alias::new("score"))
                    .to_owned(),
            );
            tx.execute(&insert).await.map_err(unavailable)?;
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(())
    }

    pub(crate) async fn sorted_replace_all(
        &self,
        key: &str,
        entries: &[(String, i64)],
        ttl: Option<Duration>,
    ) -> Result<(), CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let sorted_table = &self.tables().sorted_sets;
        let expires_at = ttl.map(|d| now.saturating_add(duration_ms(d)));

        let tx = self.database().begin().await.map_err(unavailable)?;
        let delete = Query::delete()
            .from_table(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key.clone()))
            .to_owned();
        tx.execute(&delete).await.map_err(unavailable)?;

        if !entries.is_empty() {
            let mut dedup: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
            for (member, score) in entries {
                dedup.insert(member.as_str(), *score);
            }
            let items: Vec<(&str, i64)> = dedup.into_iter().collect();
            for chunk in items.chunks(200) {
                let mut insert = Query::insert();
                insert.into_table(Alias::new(sorted_table)).columns([
                    Alias::new("set_key"),
                    Alias::new("member"),
                    Alias::new("score"),
                    Alias::new("expires_at"),
                ]);
                for &(member, score) in chunk {
                    insert.values_panic([
                        set_key.clone().into(),
                        member.into(),
                        score.into(),
                        expires_at.into(),
                    ]);
                }
                tx.execute(&insert).await.map_err(unavailable)?;
            }
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(())
    }

    #[allow(clippy::type_complexity)]
    pub(crate) async fn sorted_around(
        &self,
        key: &str,
        member: &str,
        radius: usize,
    ) -> Result<Option<Vec<(u64, String, i64)>>, CacheError> {
        let now = now_unix_ms();
        let set_key = self.sorted_key(key);
        let sorted_table = &self.tables().sorted_sets;
        let tx = self.database().begin().await.map_err(unavailable)?;

        let select_score = Query::select()
            .column(Alias::new("score"))
            .from(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key.clone()))
            .and_where(Expr::col(Alias::new("member")).eq(member))
            .cond_where(active_condition(now))
            .to_owned();
        let Some(score_row) = tx.query_one(&select_score).await.map_err(unavailable)? else {
            tx.commit().await.map_err(unavailable)?;
            return Ok(None);
        };
        let target_score: i64 = score_row.try_get("", "score").map_err(unavailable)?;

        let ahead_cond = Condition::any()
            .add(Expr::col(Alias::new("score")).gt(target_score))
            .add(
                Condition::all()
                    .add(Expr::col(Alias::new("score")).eq(target_score))
                    .add(Expr::col(Alias::new("member")).lt(member)),
            );
        let select_rank = Query::select()
            .expr_as(Expr::col(Asterisk).count(), Alias::new("cnt"))
            .from(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key.clone()))
            .cond_where(active_condition(now))
            .cond_where(ahead_cond)
            .to_owned();
        let rank_row = tx
            .query_one(&select_rank)
            .await
            .map_err(unavailable)?
            .ok_or(CacheError::Unavailable)?;
        let rank_i64: i64 = rank_row.try_get("", "cnt").map_err(unavailable)?;
        let rank = usize::try_from(rank_i64).unwrap_or(0);

        let start = rank.saturating_sub(radius);
        let end_inclusive = rank.saturating_add(radius);
        let limit = end_inclusive.saturating_sub(start).saturating_add(1);

        let select_window = Query::select()
            .columns([Alias::new("member"), Alias::new("score")])
            .from(Alias::new(sorted_table))
            .and_where(Expr::col(Alias::new("set_key")).eq(set_key))
            .cond_where(active_condition(now))
            .order_by(Alias::new("score"), Order::Desc)
            .order_by(Alias::new("member"), Order::Asc)
            .limit(u64::try_from(limit).unwrap_or(u64::MAX))
            .offset(u64::try_from(start).unwrap_or(u64::MAX))
            .to_owned();
        let rows = tx.query_all(&select_window).await.map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;

        let mut out = Vec::with_capacity(rows.len());
        for (i, row) in rows.into_iter().enumerate() {
            let m: String = row.try_get("", "member").map_err(unavailable)?;
            let s: i64 = row.try_get("", "score").map_err(unavailable)?;
            out.push(((start + i + 1) as u64, m, s));
        }
        Ok(Some(out))
    }
}
