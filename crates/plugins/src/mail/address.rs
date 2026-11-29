use crate::mail::MailError;
use lettre::message::Mailbox;
use lettre::Address;
use std::fmt;
use std::str::FromStr;

const MAX_ADDRESS_BYTES: usize = 254;
const MAX_DISPLAY_NAME_BYTES: usize = 256;

/// 经过格式与 Header 注入校验的单个邮箱地址（可选带展示名）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MailAddress {
    name: Option<String>,
    address: String,
}

impl MailAddress {
    /// 构造不带展示名的邮箱地址，强制校验 RFC 5321 长度、格式及无 CRLF/控制字符。
    pub fn new(address: impl Into<String>) -> Result<Self, MailError> {
        let address = validate_email_address(address.into().as_str())?;
        Ok(Self {
            name: None,
            address,
        })
    }

    /// 构造带展示名的邮箱地址，分别校验展示名与地址，防止借展示名中的尖括号或逗号注入额外收件人。
    pub fn named(name: impl Into<String>, address: impl Into<String>) -> Result<Self, MailError> {
        let name = validate_display_name(name.into().as_str())?;
        let address = validate_email_address(address.into().as_str())?;
        Ok(Self {
            name: Some(name),
            address,
        })
    }

    /// 解析单个邮箱字符串，支持 `user@example.com` 或 `Display Name <user@example.com>`，拒绝多地址拼接与换行注入。
    pub fn parse(raw: &str) -> Result<Self, MailError> {
        validate_header_text("email address", raw)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(MailError::invalid_request(
                "email address must not be empty",
            ));
        }
        if trimmed.contains('<') || trimmed.contains('>') {
            return parse_angle_mailbox(trimmed);
        }
        Self::new(trimmed)
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn domain(&self) -> Option<&str> {
        self.address.rsplit_once('@').map(|(_, domain)| domain)
    }

    pub(crate) fn to_mailbox(&self) -> Result<Mailbox, MailError> {
        let parsed = Address::from_str(&self.address).map_err(|error| {
            MailError::invalid_request(format!("invalid email address {:?}: {error}", self.address))
        })?;
        Ok(Mailbox::new(self.name.clone(), parsed))
    }
}

impl fmt::Display for MailAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.name {
            Some(name) => write!(formatter, "{name} <{}>", self.address),
            None => formatter.write_str(&self.address),
        }
    }
}

fn parse_angle_mailbox(trimmed: &str) -> Result<MailAddress, MailError> {
    let Some(rest) = trimmed.strip_suffix('>') else {
        return Err(MailError::invalid_request(
            "mailbox with angle brackets must end with '>'",
        ));
    };
    let Some((raw_name, raw_addr)) = rest.split_once('<') else {
        return Err(MailError::invalid_request(
            "mailbox has unmatched angle brackets",
        ));
    };
    if raw_addr.contains('<') || raw_addr.contains('>') || raw_name.contains('>') {
        return Err(MailError::invalid_request(
            "mailbox must contain exactly one address",
        ));
    }
    let addr = raw_addr.trim();
    let name = unquote_display_name(raw_name.trim());
    if name.is_empty() {
        MailAddress::new(addr)
    } else {
        MailAddress::named(name, addr)
    }
}

fn unquote_display_name(raw: &str) -> &str {
    raw.strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(raw)
        .trim()
}

pub(crate) fn validate_email_address(raw: &str) -> Result<String, MailError> {
    validate_header_text("email address", raw)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ADDRESS_BYTES {
        return Err(MailError::invalid_request(
            "email address must be 1..=254 bytes",
        ));
    }
    if trimmed.chars().any(char::is_whitespace)
        || trimmed.contains(',')
        || trimmed.contains(';')
        || trimmed.contains('<')
        || trimmed.contains('>')
    {
        return Err(MailError::invalid_request(
            "email address must be a single address without whitespace or separators",
        ));
    }
    let parsed = Address::from_str(trimmed)
        .map_err(|_| MailError::invalid_request("email address format is invalid"))?;
    Ok(parsed.to_string())
}

pub(crate) fn validate_display_name(raw: &str) -> Result<String, MailError> {
    validate_header_text("display name", raw)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(MailError::invalid_request(
            "display name must be 1..=256 bytes",
        ));
    }
    Ok(trimmed.to_owned())
}

/// 拦截 CRLF 换行注入、NUL 与 ASCII 控制字符，保证所有进入 SMTP/MIME Header 的文本单行且安全。
pub(crate) fn validate_header_text(field: &str, value: &str) -> Result<(), MailError> {
    if value.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err(MailError::invalid_request(format!(
            "{field} must not contain CR, LF, or control characters"
        )));
    }
    Ok(())
}

/// 校验自定义 Header 名：仅允许可见 ASCII token，且禁止覆写信封与 MIME 关键头。
pub(crate) fn validate_custom_header_name(name: &str) -> Result<(), MailError> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(MailError::invalid_request(
            "custom header name must be 1..=128 ASCII letters, digits, or '-'",
        ));
    }
    const RESERVED: &[&str] = &[
        "from",
        "to",
        "cc",
        "bcc",
        "subject",
        "reply-to",
        "message-id",
        "date",
        "mime-version",
        "content-type",
        "content-transfer-encoding",
        "content-disposition",
        "sender",
        "return-path",
    ];
    if RESERVED
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
    {
        return Err(MailError::invalid_request(format!(
            "header {name:?} is reserved and must be set via MailMessage methods"
        )));
    }
    Ok(())
}

/// 校验显式传入的 `Message-ID`：单行、无空白、以 `<` 开头 `>` 结尾并含 `@`。
pub(crate) fn validate_message_id(id: &str) -> Result<String, MailError> {
    validate_header_text("message_id", id)?;
    let trimmed = id.trim();
    let inner = trimmed
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .ok_or_else(|| {
            MailError::invalid_request(
                "message_id must be enclosed in angle brackets like <id@domain>",
            )
        })?;
    if inner.is_empty()
        || inner.len() > 250
        || !inner.contains('@')
        || inner.chars().any(char::is_whitespace)
        || inner.contains('<')
        || inner.contains('>')
    {
        return Err(MailError::invalid_request("message_id format is invalid"));
    }
    Ok(trimmed.to_owned())
}
