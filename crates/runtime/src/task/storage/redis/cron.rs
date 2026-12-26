use super::{RedisTaskStore, cron_record, record, retention, scripts};
use crate::task::storage::{
    CronAdmission, CronAdvance, CronCatalog, CronDue, CronList, CronOccurrenceQuery, CronScan,
    CronStore, StoredCronOccurrence, StoredCronSchedule, TaskStoreError,
};
use crate::task::{CronOccurrenceId, CronScheduleId, TaskFuture};
use bytes::Bytes;
use fred::types::Value;
use kxed_core::audit::Actor;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl CronStore for RedisTaskStore {
    fn clock_unix_ms(&self) -> TaskFuture<'_, Result<i64, TaskStoreError>> {
        Box::pin(async move {
            self.eval(&scripts::CLOCK, "clock", json!({}), &[])
                .await?
                .convert()
                .map_err(record::corrupt)
        })
    }

    fn register_cron(
        &self,
        schedule: CronAdmission,
    ) -> TaskFuture<'_, Result<StoredCronSchedule, TaskStoreError>> {
        Box::pin(async move {
            schedule.validate()?;
            let request = json!({"record": cron_record::CronRecord::new(&schedule), "by": self.by(&schedule.actor)?});
            let value = self
                .cron_call("register", schedule.id, request, &[schedule.input])
                .await?;
            cron_record::decode(value)
        })
    }

    fn get_cron(
        &self,
        id: CronScheduleId,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            let request = json!({"id": id.to_string()});
            let value = self.eval(&scripts::CRON, "get", request, &[]).await?;
            if value.is_null() {
                Ok(None)
            } else {
                cron_record::decode(value).map(Some)
            }
        })
    }

    fn scan_cron(&self, request: CronScan) -> TaskFuture<'_, Result<CronDue, TaskStoreError>> {
        Box::pin(async move {
            request.validate()?;
            let mut declarations: Vec<_> = request
                .declarations
                .iter()
                .map(record::declaration)
                .collect();
            declarations.sort_unstable();
            declarations.dedup();
            let turn = self.inner.turn.fetch_add(1, Ordering::Relaxed) % declarations.len();
            declarations.rotate_left(turn);
            let excluded: serde_json::Map<String, serde_json::Value> = request
                .excluded
                .iter()
                .map(|(id, incarnation)| {
                    let incarnation = serde_json::Value::String(const_hex::encode(incarnation));
                    (id.to_string(), incarnation)
                })
                .collect();
            let excluded_count = excluded.len();
            let value = self
                .eval(
                    &scripts::CRON,
                    "scan",
                    json!({"declarations": declarations, "limit": request.limit, "excluded": excluded, "excluded_count": excluded_count}),
                    &[],
                )
                .await?;
            let (now_unix_ms, records, reported): (i64, Vec<Value>, Vec<(String, String)>) =
                value.convert().map_err(record::corrupt)?;
            let mut corrupt = reported
                .iter()
                .map(|(id, incarnation)| cron_record::parse_key(id, incarnation))
                .collect::<Result<Vec<_>, _>>()?;
            let mut schedules = Vec::with_capacity(records.len());
            for value in records {
                let reply = value.clone();
                match cron_record::decode(value) {
                    Ok(schedule) => schedules.push(schedule),
                    Err(TaskStoreError::CorruptRecord) => corrupt.push(cron_record::key(reply)?),
                    Err(error) => return Err(error),
                }
            }
            Ok(CronDue::new(now_unix_ms, schedules).with_corrupt(corrupt))
        })
    }

    fn advance_cron(&self, advance: CronAdvance) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            advance.validate()?;
            let request = json!({
                "id": advance.id.to_string(), "incarnation": const_hex::encode(advance.incarnation),
                "scheduled": advance.scheduled_unix_ms.to_string(), "next_due": advance.next_due_unix_ms.map(|due| due.to_string()).unwrap_or_default(),
                "occurrence": format!("{:020}", advance.scheduled_unix_ms), "task": record::Record::new(&advance.task, self.inner.actor_id)?, "retention": retention(advance.retention)?,
                "by": self.by(&Actor::cron())?, "admit": advance.admit,
            });
            let cancelled = super::admission::replaced_result(&advance.task)?;
            self.cron_flag(
                "advance",
                advance.id,
                request,
                &[advance.task.input, cancelled],
            )
            .await
        })
    }

    fn cancel_cron(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
        duration: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.cron_flag("cancel", id, json!({"id": id.to_string(), "incarnation": const_hex::encode(incarnation), "retention": retention(duration)?, "by": self.by(&actor)?}), &[]).await
        })
    }

    fn replace_cron(
        &self,
        schedule: CronAdmission,
        incarnation: [u8; 16],
        next_due_unix_ms: Option<i64>,
    ) -> TaskFuture<'_, Result<Option<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            schedule.validate()?;
            let cursor = next_due_unix_ms
                .map(|due| due.to_string())
                .unwrap_or_default();
            let request = json!({"id": schedule.id.to_string(), "incarnation": const_hex::encode(incarnation), "cursor": cursor, "record": cron_record::CronRecord::new(&schedule), "by": self.by(&schedule.actor)?});
            let value = self
                .cron_call("replace", schedule.id, request, &[schedule.input])
                .await?;
            if value.is_null() {
                Ok(None)
            } else {
                cron_record::decode(value).map(Some)
            }
        })
    }

    fn cron_occurrences(
        &self,
        query: CronOccurrenceQuery,
    ) -> TaskFuture<'_, Result<Vec<StoredCronOccurrence>, TaskStoreError>> {
        Box::pin(async move {
            query.validate()?;
            let mut after = query
                .after
                .map(|after| format!("{:020}", after.scheduled_unix_ms()));
            let mut occurrences = Vec::with_capacity(query.limit);
            while occurrences.len() < query.limit {
                let value = self.eval(&scripts::CRON, "occurrences", json!({
                    "id": query.id.to_string(), "incarnation": const_hex::encode(query.incarnation),
                    "after": after.as_ref().map_or(json!(false), |after| json!(after)), "limit": query.limit - occurrences.len(),
                }), &[]).await?;
                let (records, next, done): (Vec<(String, String)>, Option<String>, bool) =
                    value.convert().map_err(record::corrupt)?;
                for (due, id) in records {
                    let due = due.parse().map_err(record::corrupt)?;
                    occurrences.push(StoredCronOccurrence {
                        id: CronOccurrenceId::new(query.id, due),
                        task_id: id.parse().map_err(record::corrupt)?,
                    });
                }
                if done {
                    break;
                }
                after = next;
            }
            Ok(occurrences)
        })
    }

    fn list_cron(
        &self,
        request: CronList,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            request.validate()?;
            let after = request
                .after
                .map_or(json!(false), |after| json!(after.to_string()));
            let body = json!({"declaration": record::declaration(&request.task_type), "after": after, "limit": request.limit});
            // 索引未补齐时脚本每次只回填一批就返回，重发直到补齐，Redis 不会被一次长脚本阻塞。
            loop {
                let value = self.eval(&scripts::CRON, "list", body.clone(), &[]).await?;
                let (complete, records): (bool, Vec<Value>) =
                    value.convert().map_err(record::corrupt)?;
                if complete {
                    return records.into_iter().map(cron_record::decode).collect();
                }
            }
        })
    }

    fn cron_catalog(
        &self,
        request: CronCatalog,
    ) -> TaskFuture<'_, Result<Vec<StoredCronSchedule>, TaskStoreError>> {
        Box::pin(async move {
            request.validate()?;
            let tasks = request.tasks.map_or(json!(false), |tasks| json!(tasks));
            let mut after = request.after.map(|after| after.to_string());
            let mut schedules = Vec::with_capacity(request.limit);
            // 按名字筛选时一次脚本只看有限个成员，没凑满一页就从脚本停下的位置重发。
            while schedules.len() < request.limit {
                let body = json!({"tasks": tasks, "after": after.as_ref().map_or(json!(false), |after| json!(after)), "limit": request.limit - schedules.len()});
                let value = self.eval(&scripts::CRON, "catalog", body, &[]).await?;
                let (records, last, done): (Vec<Value>, Option<String>, bool) =
                    value.convert().map_err(record::corrupt)?;
                for record in records {
                    schedules.push(cron_record::decode(record)?);
                }
                if done {
                    break;
                }
                after = last;
            }
            Ok(schedules)
        })
    }

    fn latest_cron_occurrence(
        &self,
        id: CronScheduleId,
        incarnation: [u8; 16],
    ) -> TaskFuture<'_, Result<Option<StoredCronOccurrence>, TaskStoreError>> {
        Box::pin(async move {
            let request =
                json!({"id": id.to_string(), "incarnation": const_hex::encode(incarnation)});
            let value = self.eval(&scripts::CRON, "latest", request, &[]).await?;
            if value.is_null() {
                return Ok(None);
            }
            let (due, task): (String, String) = value.convert().map_err(record::corrupt)?;
            Ok(Some(StoredCronOccurrence {
                id: CronOccurrenceId::new(id, due.parse().map_err(record::corrupt)?),
                task_id: task.parse().map_err(record::corrupt)?,
            }))
        })
    }
}

impl RedisTaskStore {
    async fn cron_call(
        &self,
        operation: &str,
        id: CronScheduleId,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<Value, TaskStoreError> {
        self.eval(&scripts::CRON, operation, request, bytes)
            .await
            .map_err(|error| match error {
                TaskStoreError::Unavailable => TaskStoreError::CronCommitUnknown(id),
                other => other,
            })
    }

    async fn cron_flag(
        &self,
        operation: &str,
        id: CronScheduleId,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<bool, TaskStoreError> {
        let value = self.cron_call(operation, id, request, bytes).await?;
        if value.is_null() {
            Ok(false)
        } else {
            value.convert().map_err(record::corrupt)
        }
    }
}
