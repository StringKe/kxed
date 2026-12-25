use super::{AssetSource, Assets, Style, static_content_hash};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum AssetSourceKey {
    File(&'static str, u64),
    Remote(&'static str),
}

impl AssetSourceKey {
    #[inline]
    pub(super) fn from_source(source: AssetSource) -> Self {
        match source {
            AssetSource::File {
                logical_path,
                content,
            } => Self::File(logical_path, static_content_hash(content)),
            AssetSource::Remote(url) => Self::Remote(url),
        }
    }
}

#[inline]
fn same_asset_source(left: AssetSource, right: AssetSource) -> bool {
    match (left, right) {
        (
            AssetSource::File {
                logical_path: lp,
                content: lc,
            },
            AssetSource::File {
                logical_path: rp,
                content: rc,
            },
        ) => {
            lp == rp
                && ((std::ptr::eq(lc.as_ptr(), rc.as_ptr()) && lc.len() == rc.len())
                    || static_content_hash(lc) == static_content_hash(rc))
        }
        (AssetSource::Remote(lu), AssetSource::Remote(ru)) => lu == ru,
        _ => false,
    }
}

pub(super) fn extend_unique<T: Copy>(
    target: &mut Vec<T>,
    other: &[T],
    source_of: fn(T) -> AssetSource,
) {
    if other.is_empty() {
        return;
    }
    if other.len() <= 8 && target.len() <= 32 {
        for &item in other {
            let src = source_of(item);
            if !target
                .iter()
                .any(|&existing| same_asset_source(source_of(existing), src))
            {
                target.push(item);
            }
        }
        return;
    }
    let mut keys: HashSet<AssetSourceKey> = target
        .iter()
        .map(|&item| AssetSourceKey::from_source(source_of(item)))
        .collect();
    target.extend(
        other
            .iter()
            .copied()
            .filter(|&item| keys.insert(AssetSourceKey::from_source(source_of(item)))),
    );
}

pub(super) fn core_styles() -> Vec<Style> {
    vec![
        crate::style!(file: "assets/tokens.css"),
        crate::style!(file: "assets/tokens-components.css"),
        crate::style!(file: "assets/motion.css"),
        crate::style!(file: "assets/route-skeleton.css"),
        crate::style!(file: "assets/route-skeleton-form.css"),
        crate::style!(file: "assets/livecell.css"),
        crate::style!(file: "assets/field-shell.css"),
        crate::style!(file: "assets/components.css"),
        crate::style!(file: "assets/surface.css"),
        crate::style!(file: "assets/buttons.css"),
        crate::style!(file: "assets/button-loading.css"),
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

    /// 核心样式未被 `local_dir` 覆盖时把 24 份核心 CSS 折叠为单份合并 `style.css`，返回被合并样式的 `data-kxed-asset` 键列表供运行时去重。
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

pub(crate) fn bundle_manifest() -> &'static str {
    use super::{CLIENTS_SCRIPT, UPLOAD_SCRIPT};
    use std::sync::OnceLock;
    static MANIFEST: OnceLock<String> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        #[cfg(feature = "sdui")]
        use crate::sdui::bundles;
        let scripts = [
            UPLOAD_SCRIPT,
            CLIENTS_SCRIPT,
            #[cfg(feature = "sdui")]
            bundles::SDUI_COMPONENTS_SCRIPT,
            #[cfg(feature = "sdui")]
            bundles::FORM_WIDGETS_SCRIPT,
            #[cfg(feature = "sdui")]
            bundles::RICHTEXT_SCRIPT,
            #[cfg(feature = "sdui")]
            bundles::TABLE_GRID_SCRIPT,
            #[cfg(feature = "sdui")]
            bundles::PASSKEY_SCRIPT,
            #[cfg(feature = "sdui")]
            bundles::UI_EXTRAS_SCRIPT,
        ];
        scripts
            .into_iter()
            .map(|script| {
                let name = script
                    .source
                    .public_path()
                    .and_then(|path| path.strip_prefix("kxed-"))
                    .and_then(|path| path.strip_suffix(".js"))
                    .expect("built-in script");
                format!(
                    "{name}:{:016x}",
                    static_content_hash(script.source.content())
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    })
}
