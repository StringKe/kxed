//! 运维 token 没有默认值：写在源码里的 token 对所有读到源码的人公开。`replay-dead-letters` 命令不需要它，
//! 所以「必须设置」在服务进程提供 `AdminToken` 时判定，section 只拒绝设了却过短的值。

use crate::admin::MIN_TOKEN_BYTES;
use kxed::config::{ConfigError, SecretString};
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_token)]
pub struct TaskQueuesConfig {
    #[serde(default)]
    pub admin_token: SecretString,
}

fn check_token(config: &TaskQueuesConfig) -> Result<(), String> {
    let length = config.admin_token.expose_secret().len();
    if length != 0 && length < MIN_TOKEN_BYTES {
        return Err(token_problem("admin_token"));
    }
    Ok(())
}

/// 报错只写要求，不回显 token。
fn token_problem(problem: &str) -> String {
    format!("{problem} must hold at least {MIN_TOKEN_BYTES} bytes to protect /admin/tasks")
}

pub(crate) fn token_error(problem: &str) -> ConfigError {
    ConfigError::section(TaskQueuesConfig::NAMESPACE, token_problem(problem))
}
