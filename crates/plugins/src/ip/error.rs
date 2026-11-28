use kxed_core::{AppErr, StatusCode};
use std::fmt;

/// IP 信息调用的失败类别。消息不带文件内容与更新 URL。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IpError {
    /// 数据库里这条记录无法解码，文件已损坏或格式不符。
    Lookup(String),
    /// `require_country` 判定当前请求的国家不在名单里，或查不到国家。
    CountryDenied,
}

impl IpError {
    /// 返回稳定的机器可读错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Lookup(_) => "ip_lookup_failed",
            Self::CountryDenied => "ip_country_denied",
        }
    }
}

impl fmt::Display for IpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lookup(message) => {
                write!(f, "the IP database record could not be decoded: {message}")
            }
            Self::CountryDenied => f.write_str("this service is not available in your country"),
        }
    }
}

impl std::error::Error for IpError {}

/// 名单外的国家回 403 `ip_country_denied`；记录损坏是部署问题，响应体固定为 internal error，原因只写日志。
impl From<IpError> for AppErr {
    #[track_caller]
    fn from(error: IpError) -> Self {
        match error {
            IpError::CountryDenied => {
                AppErr::new(StatusCode::FORBIDDEN, error.to_string()).with_code(error.code())
            }
            IpError::Lookup(_) => AppErr::internal(&error).with_code(error.code()),
        }
    }
}
