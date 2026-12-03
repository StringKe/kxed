//! runtime 侧的语言设置：宿主在 build 期装一次目录与可协商集合，mount 时把协商结果存进 page。

use super::mount::MountTurn;
use super::{LivecellRuntime, MountError, MountReason, MountedPage, RuntimeError, RuntimeInner};
use crate::i18n::{I18nError, I18nSetup};
use crate::{Catalog, ClientMessage, Language, Locale, LocaleInputs, Viewer};

impl RuntimeInner {
    pub(super) fn language(&self, locale: Locale) -> Language {
        Language::new(locale, self.i18n.get().map(I18nSetup::shared_catalog))
    }

    pub(super) fn admit_locale(&self, locale: Locale) -> Locale {
        match self.i18n.get() {
            Some(setup) => setup.admit(locale),
            None => Locale::en(),
        }
    }

    pub(super) fn default_locale(&self) -> Locale {
        self.i18n
            .get()
            .map(|setup| setup.default_locale().clone())
            .unwrap_or_default()
    }
}

impl LivecellRuntime {
    /// 装入文案目录与可协商的 locale 集合，只能调用一次。`default` 必须在 `supported` 里，目录非空时 `supported` 的每一项都要有目录；目录查不到的 key 先回退到 `default`，再查 `en`。
    pub fn i18n(
        &self,
        catalog: Catalog,
        default: Locale,
        supported: Vec<Locale>,
    ) -> Result<(), I18nError> {
        let setup = I18nSetup::new(catalog, default, supported)?;
        self.inner
            .i18n
            .set(setup)
            .map_err(|_| I18nError::AlreadyInstalled)
    }

    pub fn default_locale(&self) -> Locale {
        self.inner.default_locale()
    }

    /// 设定语言 Cookie 名（由宿主按 `i18n.cookie_name` 或 `<slug>_locale` 解析）；未设定时默认为 `kxed_locale`。
    pub fn set_locale_cookie_name(&self, name: impl Into<String>) {
        let name = name.into();
        if !name.trim().is_empty() {
            let _ = self.inner.locale_cookie.set(name);
        }
    }

    /// 当前生效的语言 Cookie 名。
    pub fn locale_cookie_name(&self) -> &str {
        self.inner
            .locale_cookie
            .get()
            .map(String::as_str)
            .unwrap_or(crate::i18n::LOCALE_COOKIE)
    }

    pub fn supported_locales(&self) -> Vec<Locale> {
        self.inner
            .i18n
            .get()
            .map(|setup| setup.supported().to_vec())
            .unwrap_or_else(|| vec![Locale::en()])
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        self.inner.i18n.get().map(I18nSetup::catalog)
    }

    /// `locale` 按可协商集合收窄（与 mount 同一规则）后加上应用装进 runtime 的目录，与 page 内取文案同一份；
    /// Task、命令与宿主页面已知语言时把它交给 `Builtin::text`、`Validator::run_localized` 这类方法。
    pub fn language(&self, locale: Locale) -> Language {
        self.inner.language(self.inner.admit_locale(locale))
    }

    /// 与 page 同一规则协商请求语言：`kxed_locale` cookie、账户偏好、`Accept-Language`，限定在可协商集合里，都不成立时取默认值。
    pub fn negotiate_locale(&self, inputs: LocaleInputs<'_>) -> Locale {
        crate::i18n::negotiate(inputs, &self.supported_locales(), &self.default_locale())
    }

    /// 与 `mount_in_session` 相同，page 使用宿主协商出的 `locale`；不在可协商集合里时用默认值。
    pub async fn mount_localized(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: Viewer,
        session: Option<&str>,
        locale: Locale,
    ) -> Result<MountedPage, MountError> {
        let locale = self.inner.admit_locale(locale);
        let turn = MountTurn::fresh(
            MountReason::Initial,
            self.inner.config.command_timeout,
            locale,
        );
        self.mount_internal(path, query, viewer, session, None, turn)
            .await
    }

    /// 重挂按本次请求重新协商：切换语言写入 cookie 后的重挂因此换成新语言，其余情况协商结果不变。
    pub async fn remount_localized(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
        session: Option<&str>,
        locale: Locale,
    ) -> Result<super::Remounted, RuntimeError> {
        let locale = self.inner.admit_locale(locale);
        self.remount_in(message, viewer, session, locale).await
    }
}
