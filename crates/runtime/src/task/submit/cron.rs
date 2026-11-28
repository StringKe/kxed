use crate::task::{CronSchedule, TriggerError};

/// Cron 计划参数：表达式字符串在登记时解析，要设 misfire 或 overlap 策略时才传 `CronSchedule`。
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a Cron schedule",
    label = "expected a cron expression or a `CronSchedule`",
    note = "pass the expression as a string such as \"0 */5 * * * *\", or `CronSchedule::parse(..)?.with_misfire(..)` to set a policy"
)]
pub trait IntoCronSchedule {
    fn into_cron_schedule(self) -> Result<CronSchedule, TriggerError>;
}

impl IntoCronSchedule for CronSchedule {
    fn into_cron_schedule(self) -> Result<CronSchedule, TriggerError> {
        Ok(self)
    }
}

impl IntoCronSchedule for &str {
    fn into_cron_schedule(self) -> Result<CronSchedule, TriggerError> {
        CronSchedule::parse(self)
    }
}

impl IntoCronSchedule for String {
    fn into_cron_schedule(self) -> Result<CronSchedule, TriggerError> {
        CronSchedule::parse(self)
    }
}

#[cfg(test)]
mod tests {
    use super::IntoCronSchedule;
    use crate::task::{CronMisfire, CronSchedule};

    #[test]
    fn strings_parse_and_schedules_pass_through() {
        let parsed = "0/5 * * * * *".into_cron_schedule().unwrap();
        assert_eq!(parsed, CronSchedule::parse("0/5 * * * * *").unwrap());
        assert_eq!(
            String::from("0/5 * * * * *").into_cron_schedule().unwrap(),
            parsed
        );
        let catch_up = parsed.clone().with_misfire(CronMisfire::CatchUp);
        assert_eq!(catch_up.clone().into_cron_schedule().unwrap(), catch_up);
        assert_eq!(
            "* *".into_cron_schedule().unwrap_err(),
            CronSchedule::parse("* *").unwrap_err()
        );
    }
}
