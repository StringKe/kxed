use super::{bind_statement, storage_error, SqlPush};
use kxed_core::AppErr;
use kxed_runtime::procedure::{Replay, TopicEvent};
use sea_orm::ConnectionTrait;
use serde_json::Value;

impl SqlPush {
    pub(super) async fn replay_at(
        &self,
        topic: &str,
        after: u64,
        client_epoch: Option<&str>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Replay, AppErr> {
        let topics_table = &self.tables.topics;
        let events_table = &self.tables.events;
        let storage_topic = self.scoped_topic(topic);
        let backend = self.database.get_database_backend();
        let topic_sql = format!("SELECT latest_seq, epoch FROM {topics_table} WHERE topic = ?");
        let Some(topic_row) = self
            .database
            .query_one_raw(bind_statement(
                backend,
                &topic_sql,
                vec![storage_topic.clone().into()],
            ))
            .await
            .map_err(storage_error)?
        else {
            return Ok(if after > 0 || client_epoch.is_some() {
                Replay {
                    events: Vec::new(),
                    lagged: true,
                    epoch: None,
                }
            } else {
                Replay::default()
            });
        };

        let latest_i64 = topic_row
            .try_get_by_index::<i64>(0)
            .map_err(storage_error)?;
        let epoch_raw = topic_row
            .try_get_by_index::<String>(1)
            .map_err(storage_error)?;
        let epoch = (!epoch_raw.is_empty()).then_some(epoch_raw);
        if client_epoch.is_some() && epoch.as_deref() != client_epoch {
            return Ok(Replay {
                events: Vec::new(),
                lagged: true,
                epoch,
            });
        }
        let latest = u64::try_from(latest_i64).unwrap_or(0);
        if after > latest {
            return Ok(Replay {
                events: Vec::new(),
                lagged: true,
                epoch,
            });
        }
        if after == latest {
            return Ok(Replay {
                events: Vec::new(),
                lagged: false,
                epoch,
            });
        }
        if limit == 0 {
            return Ok(Replay {
                events: Vec::new(),
                lagged: true,
                epoch,
            });
        }

        let after_i64 = i64::try_from(after).unwrap_or(i64::MAX);
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let events_sql = format!(
            "SELECT seq, name, payload FROM {events_table} \
             WHERE topic = ? AND seq > ? AND seq <= ? AND expires_at > ? \
             ORDER BY seq ASC LIMIT ?"
        );
        let rows = self
            .database
            .query_all_raw(bind_statement(
                backend,
                &events_sql,
                vec![
                    storage_topic.into(),
                    after_i64.into(),
                    latest_i64.into(),
                    now_ms.into(),
                    limit_i64.into(),
                ],
            ))
            .await
            .map_err(storage_error)?;
        let mut events = Vec::with_capacity(rows.len());
        for row in rows {
            let seq_i64 = row.try_get_by_index::<i64>(0).map_err(storage_error)?;
            let name = row.try_get_by_index::<String>(1).map_err(storage_error)?;
            let payload_raw = row.try_get_by_index::<String>(2).map_err(storage_error)?;
            let payload = serde_json::from_str::<Value>(&payload_raw).map_err(AppErr::internal)?;
            events.push(TopicEvent {
                seq: u64::try_from(seq_i64).unwrap_or(0),
                epoch: epoch.clone(),
                name,
                payload,
            });
        }

        // 严格连续性校验：after < latest 时必须非空、首条等于 after + 1、相邻严格 +1，
        // 且未被 limit 截断时末条必须等于 latest；任何缺号立即返回 lagged=true 且不返回残缺片段。
        let expected_first = after.saturating_add(1);
        let contiguous = !events.is_empty()
            && events[0].seq == expected_first
            && events.windows(2).all(|pair| pair[1].seq == pair[0].seq + 1);
        let last_seq = events.last().map_or(0, |event| event.seq);
        let missing_tail = events.len() < limit && last_seq != latest;
        if !contiguous || missing_tail {
            return Ok(Replay {
                events: Vec::new(),
                lagged: true,
                epoch,
            });
        }
        let more = last_seq < latest;
        Ok(Replay {
            events,
            lagged: more,
            epoch,
        })
    }
}
