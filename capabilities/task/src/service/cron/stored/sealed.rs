use crate::durable::cron::template::Template;
use crate::service::TaskService;
use crate::{CronScheduleError, TaskSpec};
use bytes::Bytes;

impl TaskService {
    /// 加密声明的模板落库前加密。每次加密的密文都不同：存储里同一计划的模板是密文、解开后与 `plain` 相同时沿用它，
    /// 计划 id 与重复登记、重复声明的判定因此仍按明文；存储里是明文（加 `encrypted` 之前登记的）时换成新密文。
    pub(super) fn seal_template<T: TaskSpec>(
        &self,
        template: &mut Template,
        plain: &Bytes,
        stored: Option<&[u8]>,
    ) -> Result<(), CronScheduleError> {
        if !T::ENCRYPTED {
            template.payload = plain.clone();
            return Ok(());
        }
        let app = &self.inner.runtime.app;
        let reused = stored
            .and_then(|input| Template::decode(input).ok())
            .map(|stored| stored.payload)
            .filter(|sealed| crate::sealed::is_sealed(sealed))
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
            None => crate::sealed::seal::<T>(app, plain.clone(), limit).map_err(
                |error| match error {
                    crate::codec::PayloadError::TooLarge => CronScheduleError::TooLarge,
                    crate::codec::PayloadError::Invalid => CronScheduleError::Serialization,
                },
            )?,
        };
        Ok(())
    }

    pub(super) fn sealed_unreadable<T: TaskSpec>(&self, stored: &[u8]) -> bool {
        Template::decode(stored).is_ok_and(|stored| {
            crate::sealed::is_sealed(&stored.payload)
                && crate::sealed::open::<T>(&self.inner.runtime.app, stored.payload).is_err()
        })
    }

    /// 两边都按解开后的明文比较触发计划：加上或去掉 `encrypted`、并发首次登记各自加密时，同一计划不因密文不同而冲突。
    /// 解不开（旧 key 已移出 `app.previous_keys`）按不同计划处理。
    pub(super) fn same_plan_opened<T: TaskSpec>(
        &self,
        template: &mut Template,
        plain: &Bytes,
        stored: &[u8],
    ) -> bool {
        let Ok(mut stored) = Template::decode(stored) else {
            return false;
        };
        let app = &self.inner.runtime.app;
        let Ok(opened) = crate::sealed::open::<T>(app, stored.payload.clone()) else {
            return false;
        };
        stored.payload = opened;
        let sealed = std::mem::replace(&mut template.payload, plain.clone());
        let same = template.is_same_plan(&stored);
        template.payload = sealed;
        same
    }
}
