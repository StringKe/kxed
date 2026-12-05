//! GitHub Flavored Markdown 语义提示框（`> [!NOTE]`、`> [!TIP]`、`> [!IMPORTANT]`、`> [!WARNING]`、`> [!CAUTION]`）的 HTML 渲染。

use crate::layout::icons;
use pulldown_cmark::BlockQuoteKind;

pub(super) fn open(kind: BlockQuoteKind) -> String {
    let (tone, tag, label, icon) = match kind {
        BlockQuoteKind::Note => ("note", "NOTE", "说明", icons::info()),
        BlockQuoteKind::Tip => ("tip", "TIP", "提示", icons::bulb()),
        BlockQuoteKind::Important => ("important", "IMPORTANT", "重要", icons::alert_circle()),
        BlockQuoteKind::Warning => ("warning", "WARNING", "注意", icons::alert_triangle()),
        BlockQuoteKind::Caution => ("caution", "CAUTION", "高危注意", icons::alert_octagon()),
    };
    format!(
        "<aside class=\"site-callout\" data-callout=\"{tone}\" role=\"note\"><div class=\"site-callout-head\"><span class=\"site-callout-icon\">{icon}</span><span class=\"site-callout-title\">{label}</span><span class=\"site-callout-tag\" aria-hidden=\"true\">{tag}</span></div><div class=\"site-callout-body\">"
    )
}

pub(super) const CLOSE: &str = "</div></aside>";
