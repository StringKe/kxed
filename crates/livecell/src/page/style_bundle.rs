//! 内置样式按加载顺序拼成一份 `style.css`；顺序与 `asset::bundle::core_styles` 一致，后者逐文件下发同一组源。

pub const STYLE_CSS: &str = concat!(
    include_str!("../../assets/tokens.css"),
    include_str!("../../assets/tokens-components.css"),
    include_str!("../../assets/motion.css"),
    include_str!("../../assets/route-skeleton.css"),
    include_str!("../../assets/route-skeleton-form.css"),
    include_str!("../../assets/livecell.css"),
    include_str!("../../assets/field-shell.css"),
    include_str!("../../assets/components.css"),
    include_str!("../../assets/surface.css"),
    include_str!("../../assets/buttons.css"),
    include_str!("../../assets/button-loading.css"),
    include_str!("../../assets/collections.css"),
    include_str!("../../assets/tables.css"),
    include_str!("../../assets/infolist.css"),
    include_str!("../../assets/widget.css"),
    include_str!("../../assets/uploads.css"),
    include_str!("../../assets/actions.css"),
    include_str!("../../assets/notification.css"),
    include_str!("../../assets/color.css"),
    include_str!("../../assets/layout.css"),
    include_str!("../../assets/slots.css"),
    include_str!("../../assets/table-tools.css"),
    include_str!("../../assets/fly-table-ux.css"),
    include_str!("../../assets/fly-enhancements.css"),
    include_str!("../../assets/fly-polish.css")
);
