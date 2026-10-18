//! runtime 侧的语言设置：宿主在 build 期装一次目录与可协商集合，mount 时把协商结果存进 page。

use super::mount::MountTurn;
use super::{LivecellRuntime, MountError, MountReason, MountedPage, RuntimeError, RuntimeInner};
use crate::i18n::{I18nError, I18nSetup};
use crate::{Catalog, ClientMessage, Locale, LocaleInputs, NoticeCopy, Viewer};

/// render 时取文案所需的两样东西，借用自 page 状态与 runtime。
#[derive(Clone, Copy)]
pub(super) struct TextScope<'a> {
    pub(super) locale: &'a Locale,
    pub(super) catalog: Option<&'a Catalog>,
}

impl RuntimeInner {
    pub(super) fn text<'a>(&'a self, locale: &'a Locale) -> TextScope<'a> {
        TextScope {
            locale,
            catalog: self.i18n.get().map(I18nSetup::catalog),
        }
    }

    pub(super) fn shared_catalog(&self) -> Option<std::sync::Arc<Catalog>> {
        self.i18n.get().map(I18nSetup::shared_catalog)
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
    /// 装入文案目录与可协商的 locale 集合，只能调用一次。`default` 必须在 `supported` 里，
    /// 目录非空时 `supported` 的每一项都要有目录；目录查不到的 key 先回退到 `default`，再查 `en`。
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

    /// runtime 自建提示在 `locale` 下的文案，查找顺序见 `NoticeCopy::resolve`；首屏与切换语言的响应都取这一份。
    pub fn notice_copy(&self, locale: &Locale) -> NoticeCopy {
        NoticeCopy::resolve(&crate::RenderCtx::new("", 0).with_locale(locale, self.catalog()))
    }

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
