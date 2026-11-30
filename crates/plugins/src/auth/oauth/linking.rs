use super::{OAuthError, OAuthIdentityProfile};

/// 按邮箱匹配本地账号时的安全决策结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthEmailMatch {
    /// 第三方邮箱已验证且命中本地已有主体，允许自动关联到该主体。
    LinkExisting { subject: String, email: String },
    /// 第三方邮箱已验证但本地尚无对应账号，可安全创建新本地主体并关联。
    CreateNew { verified_email: String },
}

/// 判定外部身份画像是否允许按邮箱自动关联到既有本地账号：
/// 强安全红线：仅当存在非空邮箱且提供商明确声明 `email_verified == true` 时返回 `true`，防止未验证邮箱接管他人账号。
pub fn can_auto_link_by_email(profile: &OAuthIdentityProfile) -> bool {
    profile.email_verified
        && profile
            .email
            .as_deref()
            .is_some_and(|email| !email.trim().is_empty())
}

/// 在调用方按邮箱查得可选既有主体 `existing_subject` 后做出最终关联决策；
/// 若外部身份未提供已验证邮箱，无论本地是否存在同名邮箱，一律返回 [`OAuthError::EmailNotVerified`]。
pub fn resolve_email_match(
    profile: &OAuthIdentityProfile,
    existing_subject: Option<&str>,
) -> Result<OAuthEmailMatch, OAuthError> {
    if !can_auto_link_by_email(profile) {
        return Err(OAuthError::EmailNotVerified);
    }
    let email = profile
        .email
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(OAuthError::EmailNotVerified)?
        .to_owned();
    match existing_subject
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(subject) => Ok(OAuthEmailMatch::LinkExisting {
            subject: subject.to_owned(),
            email,
        }),
        None => Ok(OAuthEmailMatch::CreateNew {
            verified_email: email,
        }),
    }
}
