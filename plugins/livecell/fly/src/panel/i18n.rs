//! Panel 的界面语言与文案目录。目录在 build 期装进 runtime，Panel 只负责把内置 FTL 与应用 FTL
//! 按语言组装好；装入 runtime 的入口是 `LivecellPlugin::catalog` 或 `LivecellRuntime::i18n`。

use super::Panel;
use kxed_livecell_sdui::{Catalog, I18nError, Locale};

impl Panel {
    /// Panel 提供的界面语言，第一项是默认语言。不设时只有 `en`。
    pub fn locales<S: Into<String>>(mut self, locales: impl IntoIterator<Item = S>) -> Self {
        self.locales = locales.into_iter().map(Into::into).collect();
        self
    }

    /// 追加一份应用自己的 FTL。内置目录不覆盖的语言要在这里补齐 `sdui-*` 与 `fly-*` 文案。
    pub fn catalog(mut self, locale: impl Into<String>, ftl: impl Into<String>) -> Self {
        self.messages.push((locale.into(), ftl.into()));
        self
    }

    /// 已解析的界面语言，第一项是默认语言。
    pub fn supported_locales(&self) -> Result<Vec<Locale>, I18nError> {
        if self.locales.is_empty() {
            return Ok(vec![Locale::en()]);
        }
        self.locales.iter().map(|tag| Locale::parse(tag)).collect()
    }

    /// 本 Panel 的文案目录：每种语言装入 SDUI 与 Fly 的内置 FTL 与应用追加的 FTL。
    /// 某种语言既没有内置目录也没有应用 FTL 时失败，不让页面静默退回英文。
    pub fn build_catalog(&self) -> Result<Catalog, I18nError> {
        let locales = self.supported_locales()?;
        let builtin = kxed_livecell_sdui::i18n::SOURCES
            .iter()
            .chain(crate::i18n::SOURCES);
        let mut builder = Catalog::builder();
        for locale in &locales {
            let mut covered = false;
            for (tag, source) in builtin.clone() {
                if Locale::parse(tag)? == *locale {
                    builder = builder.add_ftl(locale.as_str(), *source)?;
                    covered = true;
                }
            }
            for (tag, source) in &self.messages {
                if Locale::parse(tag)? == *locale {
                    builder = builder.add_ftl(locale.as_str(), source.clone())?;
                    covered = true;
                }
            }
            if !covered {
                return Err(I18nError::MissingCatalog(locale.to_string()));
            }
        }
        Ok(builder.build())
    }
}
