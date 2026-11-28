use crate::task::{
    InstanceTrigger, TaskOptions, TaskOptionsError, TaskSettings, TaskSubmitError, TriggerError,
};
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

pub(in crate::task::service) struct Timing {
    pub trigger: InstanceTrigger,
    pub due: Instant,
    /// 写进存储记录的 due：按应用时间算，`TestClock` 前移后领取按同一偏移判定到期；没有测试偏移时等于系统时钟下的到期时刻。
    pub stored_due: SystemTime,
    /// 测试记录里的执行时刻按应用时间写，与 `TestClock` 下业务算出的时刻可比。
    #[cfg(feature = "testing")]
    app_due: SystemTime,
    pub deadline: Option<Instant>,
    pub context_deadline: Option<SystemTime>,
    pub scheduled: bool,
}

impl Timing {
    pub fn new(
        trigger: InstanceTrigger,
        options: &TaskOptions,
        settings: &TaskSettings,
    ) -> Result<Self, TaskSubmitError> {
        // `.at` 与 `.deadline` 按应用时间换算成相对时长，存储与定时器仍按真实时钟：测试前移时钟后提交的时刻照常到期。
        let system_now = SystemTime::now();
        let app_now = kxed_core::clock::now();
        let instant_now = Instant::now();
        let (trigger, delay, scheduled) = match trigger {
            InstanceTrigger::Now => (InstanceTrigger::Now, Duration::ZERO, false),
            InstanceTrigger::After(after) => {
                let delay = after.delay();
                if delay.is_zero() {
                    return Err(TriggerError::ZeroDelay.into());
                }
                (InstanceTrigger::After(after), delay, true)
            }
            InstanceTrigger::At(at) => match at.when().duration_since(app_now) {
                Ok(delay) if !delay.is_zero() => (InstanceTrigger::At(at), delay, true),
                _ => (InstanceTrigger::Now, Duration::ZERO, false),
            },
        };
        if delay > settings.scheduled_horizon {
            return Err(TriggerError::Horizon {
                requested: delay,
                limit: settings.scheduled_horizon,
            }
            .into());
        }
        let system_due = system_now
            .checked_add(delay)
            .ok_or(TaskOptionsError::DeadlineBeforeTrigger)?;
        let stored_due = if delay.is_zero() {
            app_now.min(system_now)
        } else {
            app_now
                .checked_add(delay)
                .ok_or(TaskOptionsError::DeadlineBeforeTrigger)?
        };
        let absolute = options
            .deadline()
            .map(|deadline| {
                let until = deadline
                    .duration_since(app_now)
                    .map_err(|_| TaskOptionsError::DeadlineNotFuture)?;
                if until.is_zero() {
                    return Err(TaskOptionsError::DeadlineNotFuture);
                }
                if until <= delay {
                    return Err(TaskOptionsError::DeadlineBeforeTrigger);
                }
                let instant = instant_now
                    .checked_add(until)
                    .ok_or(TaskOptionsError::DeadlineNotFuture)?;
                let system = system_now
                    .checked_add(until)
                    .ok_or(TaskOptionsError::DeadlineNotFuture)?;
                Ok((instant, system))
            })
            .transpose()?;
        let due = instant_now
            .checked_add(delay)
            .ok_or(TriggerError::Horizon {
                requested: delay,
                limit: settings.scheduled_horizon,
            })?;
        let (deadline, context_deadline) = match (absolute, options.timeout()) {
            (Some((deadline, system)), None) => (Some(deadline), Some(system)),
            (None, Some(timeout)) => (due.checked_add(timeout), system_due.checked_add(timeout)),
            (None, None) => (None, None),
            (Some(_), Some(_)) => return Err(TaskOptionsError::ConflictingDeadlines.into()),
        };
        if options.timeout().is_some() && (deadline.is_none() || context_deadline.is_none()) {
            return Err(TaskOptionsError::InvalidExecutionTimeout.into());
        }
        Ok(Self {
            trigger,
            due,
            stored_due,
            #[cfg(feature = "testing")]
            app_due: app_now.checked_add(delay).unwrap_or(app_now),
            deadline,
            context_deadline,
            scheduled,
        })
    }

    /// 测试记录器看到的提交：定时提交带执行时刻，立即执行的没有。
    #[cfg(feature = "testing")]
    pub fn recorded(
        &self,
        name: &'static str,
        payload: &bytes::Bytes,
        options: &TaskOptions,
    ) -> crate::task::testing::Submitted {
        let run_at = self.scheduled.then_some(self.app_due);
        crate::task::testing::Submitted::new(name, payload, options, run_at)
    }
}
