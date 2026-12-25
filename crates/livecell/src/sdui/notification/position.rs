//! 通知在视口里的位置。取值写进通知栈的 `data-position`，样式据它定位并决定进离场方向。

/// 通知栈的位置。`Start` 与 `End` 跟随书写方向，从右往左的语言里 `TopEnd` 是左上角。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotificationPosition {
    TopStart,
    TopCenter,
    #[default]
    TopEnd,
    BottomStart,
    BottomCenter,
    BottomEnd,
}

impl NotificationPosition {
    pub(super) const ALL: [Self; 6] = [
        Self::TopStart,
        Self::TopCenter,
        Self::TopEnd,
        Self::BottomStart,
        Self::BottomCenter,
        Self::BottomEnd,
    ];

    pub const fn token(self) -> &'static str {
        match self {
            Self::TopStart => "top-start",
            Self::TopCenter => "top-center",
            Self::TopEnd => "top-end",
            Self::BottomStart => "bottom-start",
            Self::BottomCenter => "bottom-center",
            Self::BottomEnd => "bottom-end",
        }
    }

    pub(super) fn from_token(token: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|position| position.token() == token)
    }
}
