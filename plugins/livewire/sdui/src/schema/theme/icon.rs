//! 图标相对文字的位置。action 与 infolist entry 共用同一个语义，
//! 各自定义会让 `kxed_livewire_sdui::IconPosition` 无法唯一命名。

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconPosition {
    #[default]
    Before,
    After,
}
