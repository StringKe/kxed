use super::TaskService;
use super::admission::Prepared;
use crate::task::durable::followers::{Follower, Followers};
use crate::task::{InstanceTrigger, TaskOptions, TaskSpec, TaskSubmitError};

impl TaskService {
    /// `.then` 与 `.catch` 的一环：与普通提交同一套声明策略、校验与编码，接纳记录留到前一环结算时才写入。
    pub(crate) fn follower<U: TaskSpec>(
        &self,
        task: U,
        followers: Followers,
    ) -> Result<Follower, TaskSubmitError> {
        let options = TaskOptions::declared_for(&task)?.with_followers(followers);
        let Prepared {
            options,
            timing,
            payload,
            identity,
            ..
        } = self.prepare(&task, InstanceTrigger::Now, options)?;
        let actor = kxed_core::audit::current_actor();
        let admission =
            self.stored_admission::<U>((payload, &identity), &timing, &options, actor)?;
        Ok(Follower::new(U::MODE, admission))
    }
}
