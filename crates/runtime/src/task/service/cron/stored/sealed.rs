use crate::task::durable::cron::template::Template;
use crate::task::service::TaskService;
use crate::task::{CronScheduleError, TaskSpec};
use bytes::Bytes;

impl TaskService {
    /// 加密声明的模板落库前加密。每次加密的密文都不同：存储里同一计划的模板是密文、解开后与 `plain` 相同时沿用它，计划 id 与重复登记、重复声明的判定因此仍按明文；存储里是明文（加 `encrypted` 之前登记的）时换成新密文。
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
            .filter(|sealed| crate::task::sealed::is_sealed(sealed))
            .filter(|sealed| {
                matches!(crate::task::sealed::open::<T>(app, sealed.clone()), Ok(opened) if opened == *plain)
            });
        let limit = self
            .inner
            .settings
            .scheduled_bytes
            .min(T::MAX_ENCODED_INPUT_BYTES);
        template.payload = match reused {
            Some(sealed) => sealed,
            None => crate::task::sealed::seal::<T>(app, plain.clone(), limit).map_err(|error| {
                match error {
                    crate::task::codec::PayloadError::TooLarge => CronScheduleError::TooLarge,
                    crate::task::codec::PayloadError::Invalid => CronScheduleError::Serialization,
                }
            })?,
        };
        Ok(())
    }

    pub(super) fn sealed_unreadable<T: TaskSpec>(&self, stored: &[u8]) -> bool {
        Template::decode(stored).is_ok_and(|stored| {
            crate::task::sealed::is_sealed(&stored.payload)
                && crate::task::sealed::open::<T>(&self.inner.runtime.app, stored.payload).is_err()
        })
    }

    /// 解密两侧载荷后按明文比对触发计划，避免随机密文导致重复登记冲突；无法用当前配置的密钥集解密时视为不同计划。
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
        let Ok(opened) = crate::task::sealed::open::<T>(app, stored.payload.clone()) else {
            return false;
        };
        stored.payload = opened;
        let sealed = std::mem::replace(&mut template.payload, plain.clone());
        let same = template.is_same_plan(&stored);
        template.payload = sealed;
        same
    }
}
