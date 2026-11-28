use super::{TestApp, EVENT_LIMIT};
use std::time::SystemTime;

impl TestApp {
    /// `travel`、`travel_to` 或 `travel_back` 之后让 Cron 计划追上 `clock()`：到期的 occurrence 按各计划的 `CronMisfire` 与 `CronOverlap` 补出、跳过或合并后才返回，再用 `drain_tasks` 等它们执行。
    /// 只搬移计划游标，租约与保留期仍按存储时钟；计划换成新代次，之前取得的 `CronHandle` 失效，冻结只在调用时取值。
    /// 内存模式已有计划时 panic，`TestCluster` 的其他进程读不到这个偏移。
    pub async fn sync_cron_clock(&self) {
        let offset_ms = offset_ms(self.clock.now(), SystemTime::now());
        let tasks = self.task_service();
        let followed = tasks.follow_cron_clock(offset_ms);
        tokio::time::timeout(EVENT_LIMIT, followed)
            .await
            .unwrap_or_else(|_| {
                panic!("the Cron schedules did not follow the clock within EVENT_LIMIT")
            })
            .unwrap_or_else(|error| panic!("syncing the Cron clock failed: {error}"));
    }
}

/// 应用时间减系统时间，四舍五入到毫秒：两次取时之间的微秒差不能让整天的偏移少一毫秒。
fn offset_ms(app: SystemTime, system: SystemTime) -> i64 {
    let micros = |ahead: std::time::Duration| i64::try_from(ahead.as_micros()).unwrap_or(i64::MAX);
    let signed = match app.duration_since(system) {
        Ok(ahead) => micros(ahead),
        Err(behind) => -micros(behind.duration()),
    };
    (signed + signed.signum() * 500) / 1000
}

#[cfg(test)]
mod tests {
    use super::offset_ms;
    use std::time::{Duration, SystemTime};

    #[test]
    fn the_offset_rounds_to_the_nearest_millisecond_in_both_directions() {
        let system = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let day = Duration::from_secs(86_400);
        let ahead = system + day - Duration::from_micros(40);
        assert_eq!(offset_ms(ahead, system), 86_400_000);
        let behind = system - day + Duration::from_micros(40);
        assert_eq!(offset_ms(behind, system), -86_400_000);
        assert_eq!(offset_ms(system, system), 0);
    }
}
