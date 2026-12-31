//! 核心样式清单只在这里写一次：`STYLE_CSS` 按这个顺序拼成一份 `style.css`，`core_styles` 逐文件下发同一组源。

macro_rules! core_style_files {
    ($($path:literal),+ $(,)?) => {
        pub const STYLE_CSS: &str = concat!(
            $(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path))),+
        );

        pub(crate) fn core_styles() -> Vec<crate::Style> {
            vec![$(crate::style!(file: $path)),+]
        }
    };
}

core_style_files![
    "assets/tokens.css",
    "assets/tokens-components.css",
    "assets/motion.css",
    "assets/route-skeleton.css",
    "assets/route-skeleton-form.css",
    "assets/livecell.css",
    "assets/input.css",
    "assets/field-shell.css",
    "assets/components.css",
    "assets/tag.css",
    "assets/layouts.css",
    "assets/surface.css",
    "assets/buttons.css",
    "assets/button-loading.css",
    "assets/collections.css",
    "assets/tables.css",
    "assets/infolist.css",
    "assets/widget.css",
    "assets/actions.css",
    "assets/notification.css",
    "assets/color.css",
    "assets/button-variants.css",
    "assets/layout.css",
    "assets/slots.css",
    "assets/table-tools.css",
    "assets/fly-table-ux.css",
    "assets/block.css",
    "assets/table.css",
    "assets/stat.css",
];
