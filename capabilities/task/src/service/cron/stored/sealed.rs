use crate::durable::cron::template::Template;
use crate::service::TaskService;
use crate::{CronScheduleError, TaskSpec};
use bytes::Bytes;

impl TaskService {
    /// 加密声明的模板落库前加密。每次加密的密文都不同：存储里同一计划的模板解开后与 `plain` 相同时沿用它的密文，
    /// 计划 id 与重复登记、重复声明的判定因此仍按明文。
    pub(super) fn seal_template<T: TaskSpec>(
        &self,
        template: &mut Template,
        plain: &Bytes,
        stored: Option<&[u8]>,
    ) -> Result<(), CronScheduleError> {
        if !T::ENCRYPTED {
            return Ok(());
        }
        let app = &self.inner.runtime.app;
        let reused = stored
            .and_then(|input| Template::decode(input).ok())
            .map(|stored| stored.payload)
            .filter(|sealed| {
                matches!(crate::sealed::open::<T>(app, sealed.clone()), Ok(opened) if opened == *plain)
            });
        let limit = self
            .inner
            .settings
            .scheduled_bytes
            .min(T::MAX_ENCODED_INPUT_BYTES);
        template.payload = match reused {
            Some(sealed) => sealed,
            None => crate::sealed::seal::<T>(app, plain.clone(), limit).map_err(|error| match error {
                crate::codec::PayloadError::TooLarge => CronScheduleError::TooLarge,
                crate::codec::PayloadError::Invalid => CronScheduleError::Serialization,
            })?,
        };
        Ok(())
    }
}
