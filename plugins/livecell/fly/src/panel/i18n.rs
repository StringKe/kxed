//! Panel 的文案目录。可协商的语言与默认语言只由 `livecell.i18n.*` 声明，Panel 不另列一份：
//! 目录装下内置与应用提供的全部语言，`LivecellPlugin` build 期校验配置里的每种语言都在目录里。

use super::Panel;
use kxed_livecell_sdui::{Catalog, I18nError};

impl Panel {
    /// 追加一份应用自己的 FTL。内置目录不覆盖的语言要在这里补齐 `sdui-*` 与 `fly-*` 文案。
    pub fn catalog(mut self, locale: impl Into<String>, ftl: impl Into<String>) -> Self {
        self.messages.push((locale.into(), ftl.into()));
        self
    }

    /// 本 Panel 的文案目录：SDUI 与 Fly 内置的 `en`、`zh-CN` 加上应用经 [`Self::catalog`] 追加的语言，
    /// 同一语言的内置与应用 FTL 合在一起。交给 `LivecellPlugin::with_catalog`；Panel 要连库才能构造时，
    /// 在 main 里用 [`crate::i18n::catalog`] 加应用 FTL 构造目录，预检才拿得到带目录的实例。
    pub fn build_catalog(&self) -> Result<Catalog, I18nError> {
        let builtin = kxed_livecell_sdui::i18n::SOURCES
            .iter()
            .chain(crate::i18n::SOURCES)
            .map(|(tag, source)| (*tag, *source));
        let application = self
            .messages
            .iter()
            .map(|(tag, source)| (tag.as_str(), source.as_str()));
        let mut builder = Catalog::builder();
        for (tag, source) in builtin.chain(application) {
            builder = builder.add_ftl(tag, source)?;
        }
        Ok(builder.build())
    }
}
