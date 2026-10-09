//! 运维 token 没有默认值：写在源码里的 token 对所有读到源码的人公开。`replay-dead-letters` 命令不需要它，
//! 所以「必须设置」在服务进程构造应用时判定，section 只拒绝设了却过短的值。

use crate::admin::MIN_TOKEN_BYTES;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::{ConfigError, SecretString};

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct TaskQueuesConfig {
    pub admin_token: SecretString,
}

kxed::config_section!(TaskQueuesConfig);

impl ConfigSection for TaskQueuesConfig {
    const NAMESPACE: &'static str = "task_queues";

    fn defaults() -> Value {
        json!({ "admin_token": "" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let length = self.admin_token.expose_secret().len();
        if length != 0 && length < MIN_TOKEN_BYTES {
            return Err(token_error("admin_token"));
        }
        Ok(())
    }
}

/// 报错只写要求，不回显 token。
pub(crate) fn token_error(problem: &str) -> ConfigError {
    ConfigError::Section {
        namespace: TaskQueuesConfig::NAMESPACE,
        message: format!(
            "{problem} must hold at least {MIN_TOKEN_BYTES} bytes to protect /admin/tasks"
        ),
    }
}
