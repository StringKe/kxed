use super::{AssetSource, Assets, Style};
use std::collections::HashSet;

pub(super) fn core_styles() -> Vec<Style> {
    vec![
        crate::style!(file: "assets/tokens.css"),
        crate::style!(file: "assets/motion.css"),
        crate::style!(file: "assets/route-skeleton.css"),
        crate::style!(file: "assets/livecell.css"),
        crate::style!(file: "assets/components.css"),
        crate::style!(file: "assets/surface.css"),
        crate::style!(file: "assets/buttons.css"),
        crate::style!(file: "assets/collections.css"),
        crate::style!(file: "assets/tables.css"),
        crate::style!(file: "assets/infolist.css"),
        crate::style!(file: "assets/widget.css"),
        crate::style!(file: "assets/uploads.css"),
        crate::style!(file: "assets/actions.css"),
        crate::style!(file: "assets/notification.css"),
        crate::style!(file: "assets/color.css"),
        crate::style!(file: "assets/layout.css"),
        crate::style!(file: "assets/slots.css"),
        crate::style!(file: "assets/table-tools.css"),
        crate::style!(file: "assets/fly-table-ux.css"),
        crate::style!(file: "assets/fly-enhancements.css"),
        crate::style!(file: "assets/fly-polish.css"),
    ]
}

pub(super) fn core_style_bundle() -> Style {
    Style {
        source: AssetSource::File {
            logical_path: "assets/style.css",
            content: crate::STYLE_CSS,
        },
    }
}

pub(crate) fn core_style_keys() -> HashSet<String> {
    let mut keys: HashSet<String> = core_styles().into_iter().map(|s| s.source.key()).collect();
    keys.insert(core_style_bundle().source.key());
    keys
}

impl Assets {
    pub(crate) fn has_unmodified_core_styles(&self) -> bool {
        let core = core_styles();
        self.styles.len() >= core.len() && self.styles[..core.len()] == core[..]
    }

    /// 核心样式未被 `local_dir` 覆盖时把 21 份核心 CSS 折叠为单份合并 `style.css`，返回被合并样式的 `data-kxed-asset` 键列表供运行时去重。
    pub(crate) fn collapse_core_styles(&mut self) -> Option<String> {
        if !self.has_unmodified_core_styles() {
            return None;
        }
        let core = core_styles();
        let core_keys: HashSet<String> = core.iter().map(|s| s.source.key()).collect();
        let bundled = core
            .iter()
            .map(|s| format!("style:{}", s.source.key()))
            .collect::<Vec<_>>()
            .join(" ");
        let mut next = Vec::with_capacity(self.styles.len() - core.len() + 1);
        next.push(core_style_bundle());
        for style in self.styles.drain(..) {
            if !core_keys.contains(&style.source.key()) {
                next.push(style);
            }
        }
        self.styles = next;
        Some(bundled)
    }
}
