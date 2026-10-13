use crate::{
    InstanceTrigger, TaskOptions, TaskOptionsError, TaskSettings, TaskSubmitError, TriggerError,
};
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

pub(in crate::service) struct Timing {
    pub trigger: InstanceTrigger,
    pub due: Instant,
    pub system_due: SystemTime,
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
        let system_now = SystemTime::now();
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
            InstanceTrigger::At(at) => match at.when().duration_since(system_now) {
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
        let absolute = options
            .deadline()
            .map(|deadline| {
                let until = deadline
                    .duration_since(system_now)
                    .map_err(|_| TaskOptionsError::DeadlineNotFuture)?;
                if until.is_zero() {
                    return Err(TaskOptionsError::DeadlineNotFuture);
                }
                if deadline
                    .duration_since(system_due)
                    .map_or(true, |remaining| remaining.is_zero())
                {
                    return Err(TaskOptionsError::DeadlineBeforeTrigger);
                }
                instant_now
                    .checked_add(until)
                    .ok_or(TaskOptionsError::DeadlineNotFuture)
            })
            .transpose()?;
        let due = instant_now
            .checked_add(delay)
            .ok_or(TriggerError::Horizon {
                requested: delay,
                limit: settings.scheduled_horizon,
            })?;
        let (deadline, context_deadline) = match (absolute, options.timeout()) {
            (Some(deadline), None) => (Some(deadline), options.deadline()),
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
            system_due,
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
    ) -> crate::testing::Submitted {
        let run_at = self.scheduled.then_some(self.system_due);
        crate::testing::Submitted::new(name, payload, options, run_at)
    }
}
