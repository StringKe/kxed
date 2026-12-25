//! `CronSchedule` 增量频率与时区构造器（与 `calendar.rs` 的 `hourly_at`/`daily_at`/`weekly_at` 互补）。

use super::{CronSchedule, TriggerError};

const VALID_WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

impl CronSchedule {
    /// 每 `n` 秒触发一次（`1..=59`），等价于 `0/{n} * * * * *`。
    pub fn every_seconds(n: u8) -> Result<Self, TriggerError> {
        if !(1..=59).contains(&n) {
            return Err(TriggerError::CronSyntax(format!(
                "every_seconds requires 1..=59, got {n}"
            )));
        }
        Self::parse(format!("0/{n} * * * * *"))
    }

    /// 每 `n` 分钟整秒触发一次（`1..=59`），等价于 `0 0/{n} * * * *`。
    pub fn every_minutes(n: u8) -> Result<Self, TriggerError> {
        if !(1..=59).contains(&n) {
            return Err(TriggerError::CronSyntax(format!(
                "every_minutes requires 1..=59, got {n}"
            )));
        }
        Self::parse(format!("0 0/{n} * * * *"))
    }

    /// 每周指定星期名（`SUN`..`SAT`，大小写不敏感）的 `hour:minute:00` 触发。
    pub fn weekly_on(weekday: &str, hour: u8, minute: u8) -> Result<Self, TriggerError> {
        let upper = weekday.trim().to_ascii_uppercase();
        if !VALID_WEEKDAYS.contains(&upper.as_str()) {
            return Err(TriggerError::CronSyntax(format!(
                "weekly_on weekday must be one of SUN..SAT, got `{weekday}`"
            )));
        }
        if hour > 23 {
            return Err(TriggerError::CronSyntax(format!(
                "weekly_on hour requires 0..=23, got {hour}"
            )));
        }
        if minute > 59 {
            return Err(TriggerError::CronSyntax(format!(
                "weekly_on minute requires 0..=59, got {minute}"
            )));
        }
        Self::parse(format!("0 {minute} {hour} * * {upper}"))
    }

    /// 为已解析的计划附加或替换 `CRON_TZ=<iana_tz>` 时区（保留原有 `misfire` 与 `overlap` 策略）。
    pub fn with_timezone(self, tz: &str) -> Result<Self, TriggerError> {
        let tz = tz.trim();
        if tz.is_empty() {
            return Err(TriggerError::CronSyntax(
                "timezone must not be empty".to_owned(),
            ));
        }
        let body = &self.source[self.body..];
        let misfire = self.misfire;
        let overlap = self.overlap;
        Ok(Self::parse(format!("CRON_TZ={tz} {body}"))?
            .with_misfire(misfire)
            .with_overlap(overlap))
    }
}

#[cfg(test)]
mod tests {
    use super::CronSchedule;
    use crate::task::{CronMisfire, CronOverlap};

    #[test]
    fn dsl_constructors_accept_valid_ranges_and_reject_out_of_bounds() {
        for n in 1..=59 {
            assert!(CronSchedule::every_seconds(n).is_ok());
            assert!(CronSchedule::every_minutes(n).is_ok());
        }
        assert!(CronSchedule::every_seconds(0).is_err());
        assert!(CronSchedule::every_seconds(60).is_err());
        assert!(CronSchedule::every_minutes(0).is_err());
        assert!(CronSchedule::every_minutes(60).is_err());
        for wd in ["sun", "MON", "Tue", "WED", "thu", "FRI", "sat"] {
            assert!(CronSchedule::weekly_on(wd, 9, 30).is_ok());
        }
        assert!(CronSchedule::weekly_on("FUND", 9, 30).is_err());
        assert!(CronSchedule::weekly_on("MON", 24, 0).is_err());
        assert!(CronSchedule::weekly_on("MON", 9, 60).is_err());

        let tz = CronSchedule::daily_at(3, 15)
            .unwrap()
            .with_misfire(CronMisfire::Skip)
            .with_overlap(CronOverlap::Skip)
            .with_timezone("Asia/Shanghai")
            .unwrap();
        assert_eq!(tz.misfire(), CronMisfire::Skip);
        assert_eq!(tz.overlap(), CronOverlap::Skip);
        assert!(
            tz.persisted_expression()
                .starts_with("CRON_TZ=Asia/Shanghai ")
        );
        assert!(
            CronSchedule::daily_at(3, 15)
                .unwrap()
                .with_timezone("")
                .is_err()
        );
    }
}
