//! 媒体展示组件：`Avatar`、`AvatarGroup` 与 `Image`，对标 Mantine 9 的 Avatar 与 Image。
//! 三者只读传入的取值，不取数、不轮询；图片加载失败的回退靠 runtime 的
//! `data-livecell-hide-broken` 与 CSS 完成。

mod avatar;
mod group;
mod image;
#[cfg(test)]
mod tests;

pub use avatar::Avatar;
pub use group::AvatarGroup;
pub use image::{Image, ImageFit};

use crate::schema::{ElementKind, Size};

/// 媒体组件样式表。只有用到本模块的组件时才随 `Html` 上浮。
pub(crate) fn media_style() -> crate::Style {
    crate::style!(file: "assets/media.css")
}

const AVATAR: ElementKind = ElementKind::new("kxed-avatar");
const AVATAR_SQUARE: ElementKind = ElementKind::new("kxed-avatar-square");
const AVATAR_FALLBACK: ElementKind = ElementKind::new("kxed-avatar-fallback");
const AVATAR_IMAGE: ElementKind = ElementKind::new("kxed-avatar-image");
const AVATAR_GROUP: ElementKind = ElementKind::new("kxed-avatar-group");
const AVATAR_MORE: ElementKind = ElementKind::new("kxed-avatar-more");

/// 头像尺寸映射到 `data-kxed-size`，与 Transfer、Cascader 等选择器字段同一套 token。
pub(crate) const fn size_token(size: Size) -> &'static str {
    match size {
        Size::Small => "sm",
        Size::Medium => "md",
        Size::Large => "lg",
    }
}

/// 名字的稳定哈希，FNV-1a 64 位。只用于头像取色，不追求密码学强度，手写几行即可，不必新增依赖。
pub(crate) fn stable_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
