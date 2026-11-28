//! TOTP 三个流程的页面 Schema：验证、启用与停用。三者共用同一个验证码字段形状，因此六位数字的 HTML 约束与服务端判定只声明一次。

mod challenge;
mod disable;
mod setup;

pub use challenge::TotpChallengeForm;
pub use disable::{TotpDisableForm, RULE_PASSWORD_OR_CODE};
pub use setup::TotpSetupForm;

use crate::sdui::schema::{Closure, Rule};
use crate::sdui::TextInput;

pub const FIELD_TOTP_CODE: &str = "totp_code";
pub const FIELD_TOTP_SECRET: &str = "totp_secret";
pub const FIELD_TOTP_URI: &str = "totp_uri";
pub const FIELD_RECOVERY_ACKNOWLEDGED: &str = "recovery_codes_saved";
pub const FIELD_CURRENT_PASSWORD: &str = "current_password";

/// RFC 6238 的默认位数。认证器应用生成的就是六位，改这个值等于换掉一套算法参数。
pub const TOTP_CODE_LENGTH: usize = 6;

/// 验证码的 HTML pattern。同一份声明既写进控件属性又用于服务端判定。
pub const TOTP_CODE_PATTERN: &str = "[0-9]{6}";

/// 验证码输入框的共同形状：数字键盘、一次性验证码自动填充、六位定长与格式判定。必填与否由调用方补，停用流程里验证码是两选一而不是必填。
pub(super) fn code_field(name: &str, label: Closure<String>) -> TextInput {
    TextInput::make(name.to_string())
        .label(label)
        .inputmode("numeric")
        .autocomplete("one-time-code")
        .min_length(TOTP_CODE_LENGTH)
        .max_length(TOTP_CODE_LENGTH)
        .extra_input_attribute("spellcheck", "false")
        .rule(Rule::regex(TOTP_CODE_PATTERN, "sdui-totp-code-format"))
}
