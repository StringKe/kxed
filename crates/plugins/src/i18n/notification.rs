use crate::i18n::SiteI18n;
use kxed_i18n::{negotiate, I18n, Locale, LocaleInputs, TextDirection};

/// 异步通知（短信/邮件/推送）的目标语言解析结果，同时透传 RTL/LTR 排版方向。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationLocale {
    locale: Locale,
    direction: TextDirection,
}

impl NotificationLocale {
    /// 按「目标用户 `preferred_locale` -> 请求/站点兜底语言 -> 默认语言」在 `supported` 中解析通知语言。
    pub fn resolve(
        preferred_locale: Option<&str>,
        fallback_locale: Option<&str>,
        supported: &[Locale],
        default: &Locale,
    ) -> Self {
        let locale = negotiate(
            LocaleInputs {
                path: None,
                cookie: preferred_locale,
                viewer: fallback_locale,
                accept_language: None,
            },
            supported,
            default,
        );
        let direction = locale.direction();
        Self { locale, direction }
    }

    /// 结合 [`I18n`] 词库支持集解析异步通知目标语言。
    pub fn from_i18n(
        i18n: &I18n,
        preferred_locale: Option<&str>,
        request_fallback: Option<&Locale>,
    ) -> Self {
        Self::resolve(
            preferred_locale,
            request_fallback.map(Locale::as_str),
            i18n.supported(),
            i18n.default_locale(),
        )
    }

    /// 结合站点分层翻译视图 [`SiteI18n`] 解析异步通知目标语言。
    pub fn from_site_i18n(
        site_i18n: &SiteI18n,
        preferred_locale: Option<&str>,
        request_fallback: Option<&Locale>,
    ) -> Self {
        Self::resolve(
            preferred_locale,
            request_fallback.map(Locale::as_str),
            site_i18n.supported(),
            site_i18n.default_locale(),
        )
    }

    pub fn locale(&self) -> &Locale {
        &self.locale
    }

    pub fn direction(&self) -> TextDirection {
        self.direction
    }

    pub fn is_rtl(&self) -> bool {
        self.direction.is_rtl()
    }

    pub fn dir_attr(&self) -> &'static str {
        self.direction.as_str()
    }
}

/// 已渲染完成的多语言异步通知内容（携带语言标签与 `TextDirection` 供邮件 HTML / 推送模板透传）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedNotification {
    pub locale: Locale,
    pub direction: TextDirection,
    pub subject: String,
    pub body: String,
}

impl RenderedNotification {
    pub fn is_rtl(&self) -> bool {
        self.direction.is_rtl()
    }

    pub fn dir_attr(&self) -> &'static str {
        self.direction.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::SiteI18n;
    use kxed_i18n::{Catalog, MessageArg};
    use std::sync::Arc;

    #[test]
    fn notification_locale_prefers_user_preference_then_fallback_and_carries_rtl_direction() {
        let en = Locale::en();
        let zh = Locale::parse("zh-CN").unwrap();
        let ur = Locale::parse("ur-PK").unwrap();
        let supported = vec![en.clone(), zh.clone(), ur.clone()];

        let user_rtl = NotificationLocale::resolve(Some("ur-PK"), Some("zh-CN"), &supported, &en);
        assert_eq!(user_rtl.locale().as_str(), "ur-PK");
        assert_eq!(user_rtl.direction(), TextDirection::Rtl);
        assert!(user_rtl.is_rtl());
        assert_eq!(user_rtl.dir_attr(), "rtl");

        let fallback = NotificationLocale::resolve(Some("fr-FR"), Some("zh-CN"), &supported, &en);
        assert_eq!(fallback.locale().as_str(), "zh-CN");
        assert_eq!(fallback.direction(), TextDirection::Ltr);
        assert!(!fallback.is_rtl());
        assert_eq!(fallback.dir_attr(), "ltr");

        let default_used = NotificationLocale::resolve(None, Some("ja"), &supported, &en);
        assert_eq!(default_used.locale().as_str(), "en");
    }

    #[test]
    fn site_i18n_renders_multilingual_notification_with_site_override_and_rtl() {
        let base_catalog = Catalog::builder()
            .add_ftl(
                "en",
                "otp-subject = Verification Code\notp-body = Code: { $code }\n",
            )
            .unwrap()
            .add_ftl(
                "ar",
                "otp-subject = رمز التحقق\notp-body = الرمز: { $code }\n",
            )
            .unwrap()
            .build();
        let site_catalog = Catalog::builder()
            .add_ftl("ar", "otp-subject = رمز الدخول السريع\n")
            .unwrap()
            .build();
        let ar = Locale::parse("ar").unwrap();
        let base = Arc::new(
            I18n::new(base_catalog, Locale::en(), vec![Locale::en(), ar.clone()]).unwrap(),
        );
        let site = SiteI18n::new(base, Some(Arc::new(site_catalog)), Some("mena".to_owned()));

        let target = site.resolve_notification_locale(Some("ar"), Some(&Locale::en()));
        assert!(target.is_rtl());

        let rendered = site.render_notification(
            &target,
            "otp-subject",
            "otp-body",
            &[("code", MessageArg::from("654321"))],
        );
        assert_eq!(rendered.locale, ar);
        assert_eq!(rendered.direction, TextDirection::Rtl);
        assert_eq!(rendered.dir_attr(), "rtl");
        assert_eq!(rendered.subject, "رمز الدخول السريع");
        assert!(rendered.body.contains("654321"), "{}", rendered.body);
    }
}
