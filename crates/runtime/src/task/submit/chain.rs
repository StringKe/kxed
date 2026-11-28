use crate::task::durable::followers::{Follower, Followers};
use crate::task::{TaskService, TaskSpec, TaskSubmitError};

type Link = Box<dyn FnOnce(&TaskService, Followers) -> Result<Follower, TaskSubmitError> + Send>;

/// `.then` 与 `.catch` 收集的后继，`.await` 时才编码：编码要用 service 的声明与容量校验。
#[derive(Default)]
pub(super) struct Chain {
    then: Vec<Link>,
    catch: Vec<Link>,
}

impl Chain {
    pub(super) fn then<U: TaskSpec>(&mut self, task: U) {
        self.then.push(link(task));
    }

    pub(super) fn catch<U: TaskSpec>(&mut self, task: U) {
        self.catch.push(link(task));
    }

    /// 从链尾往前编：每一环的信封里带着下一环，全部 catch 挂在每一环上，链上任一环失败都会接纳。
    pub(super) fn build(self, service: &TaskService) -> Result<Followers, TaskSubmitError> {
        let catch = self
            .catch
            .into_iter()
            .map(|link| link(service, Followers::default()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut next = Followers {
            then: Vec::new(),
            catch: catch.clone(),
        };
        for link in self.then.into_iter().rev() {
            let follower = link(service, next)?;
            next = Followers {
                then: vec![follower],
                catch: catch.clone(),
            };
        }
        Ok(next)
    }
}

fn link<U: TaskSpec>(task: U) -> Link {
    Box::new(move |service: &TaskService, followers: Followers| service.follower(task, followers))
}
