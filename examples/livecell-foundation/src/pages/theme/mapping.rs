//! kxed 设计变量与 Mantine 9.9.1 CSS 变量的对照，主题页照此列表逐行渲染，供对着 mantine.dev 核对取值。

/// `(kxed 变量, Mantine 变量, 说明)`；`<c>` 指 14 个命名色，`<s>` 指 0 到 9 档。
pub const MAPPED: &[(&str, &str, &str)] = &[
    ("--kxed-<c>-<s>", "--mantine-color-<c>-<s>", "色板逐档相同"),
    (
        "--kxed-white / --kxed-black",
        "--mantine-color-white / -black",
        "",
    ),
    (
        "--kxed-primary",
        "--mantine-primary-color-filled",
        "亮 6 暗 8",
    ),
    (
        "--kxed-primary-hover",
        "--mantine-primary-color-filled-hover",
        "亮 7 暗 9",
    ),
    (
        "--kxed-primary-light",
        "--mantine-primary-color-light",
        "亮 1，暗 9 档混 50% 黑",
    ),
    (
        "--kxed-primary-light-hover",
        "--mantine-primary-color-light-hover",
        "亮 2，暗 9 档混 30% 黑",
    ),
    (
        "--kxed-primary-light-color",
        "--mantine-primary-color-light-color",
        "亮 9 暗 0",
    ),
    (
        "--kxed-primary-text",
        "--mantine-color-blue-text",
        "亮 6 暗 4",
    ),
    (
        "--kxed-primary-outline-hover",
        "--mantine-color-blue-outline-hover",
        "6/4 档的 5% 透明度",
    ),
    (
        "--kxed-primary-fg",
        "--mantine-color-white",
        "实心变体的文字",
    ),
    (
        "--kxed-success-*",
        "--mantine-color-green-*",
        "同 primary 一族的规则",
    ),
    ("--kxed-warning-*", "--mantine-color-orange-*", "同上"),
    ("--kxed-danger-*", "--mantine-color-red-*", "同上"),
    ("--kxed-info-*", "--mantine-color-cyan-*", "同上"),
    (
        "--kxed-body / --kxed-canvas",
        "--mantine-color-body",
        "white / dark-7",
    ),
    ("--kxed-text", "--mantine-color-text", "black / dark-0"),
    ("--kxed-bright", "--mantine-color-bright", "black / white"),
    ("--kxed-muted", "--mantine-color-dimmed", "gray-6 / dark-2"),
    (
        "--kxed-placeholder",
        "--mantine-color-placeholder",
        "gray-5 / dark-3",
    ),
    (
        "--kxed-surface",
        "--mantine-color-default",
        "white / dark-6",
    ),
    (
        "--kxed-default-hover",
        "--mantine-color-default-hover",
        "gray-0 / dark-5",
    ),
    (
        "--kxed-border",
        "--mantine-color-default-border",
        "gray-4 / dark-4",
    ),
    (
        "--kxed-disabled",
        "--mantine-color-disabled",
        "gray-2 / dark-6",
    ),
    (
        "--kxed-disabled-color",
        "--mantine-color-disabled-color",
        "gray-5 / dark-3",
    ),
    (
        "--kxed-disabled-border",
        "--mantine-color-disabled-border",
        "gray-3 / dark-4",
    ),
    (
        "--kxed-ring",
        "--mantine-primary-color-filled",
        "焦点 outline 2px，偏移 2px",
    ),
    (
        "--kxed-divider",
        "Paper / Divider / Table 的边框",
        "gray-3 / dark-4，Mantine 写在组件里",
    ),
    ("--kxed-code-bg", "Code / Kbd 的底色", "gray-0 / dark-6"),
    ("--kxed-track", "Progress 轨道", "gray-2 / dark-4"),
    ("--kxed-skeleton", "Skeleton", "gray-3 / dark-4"),
    (
        "--kxed-segmented-bg / -thumb",
        "SegmentedControl 底与滑块",
        "gray-1 / dark-8，white / dark-5",
    ),
    (
        "--kxed-rating-empty / -fill",
        "Rating 空星与实星",
        "gray-3 / dark-3，yellow 实心色",
    ),
    ("--kxed-overlay", "Overlay", "rgba(0, 0, 0, .6)"),
    ("--kxed-tooltip-bg / -fg", "Tooltip", "gray-9 / gray-2"),
    (
        "--kxed-radius-xs..xl",
        "--mantine-radius-xs..xl",
        "2 / 4 / 8 / 16 / 32px",
    ),
    ("--kxed-radius", "--mantine-radius-default", "md"),
    (
        "--kxed-spacing-xs..xl",
        "--mantine-spacing-xs..xl",
        "10 / 12 / 16 / 20 / 32px",
    ),
    (
        "--kxed-font-size-xs..xl",
        "--mantine-font-size-xs..xl",
        "12 / 14 / 16 / 18 / 20px",
    ),
    (
        "--kxed-line-height-xs..xl",
        "--mantine-line-height-xs..xl",
        "1.4 / 1.45 / 1.55 / 1.6 / 1.65",
    ),
    (
        "--kxed-font-size-body / --kxed-line-height-body",
        "--mantine-font-size-md / --mantine-line-height",
        "16px / 1.55",
    ),
    (
        "--kxed-font-size-h1..h6",
        "--mantine-h1..h6-font-size",
        "34 / 26 / 22 / 18 / 16 / 14px",
    ),
    (
        "--kxed-line-height-h1..h6",
        "--mantine-h1..h6-line-height",
        "1.3 / 1.35 / 1.4 / 1.45 / 1.5 / 1.5",
    ),
    (
        "--kxed-font-weight-regular / medium / bold",
        "--mantine-font-weight-regular / medium / bold",
        "400 / 600 / 700",
    ),
    (
        "--kxed-shadow-xs..xl",
        "--mantine-shadow-xs..xl",
        "亮暗同一套",
    ),
    ("--kxed-font-mono", "--mantine-font-family-monospace", ""),
    (
        "--kxed-control-height-xs..xl",
        "Button / Input --*-height-xs..xl",
        "30 / 36 / 42 / 50 / 60px",
    ),
    (
        "--kxed-control-height-compact-xs..xl",
        "Button --button-height-compact-xs..xl",
        "22 / 26 / 30 / 34 / 40px",
    ),
    (
        "--kxed-button-px-xs..xl",
        "Button --button-padding-x-xs..xl",
        "14 / 18 / 22 / 26 / 32px，compact 7 / 8 / 10 / 12 / 14px",
    ),
    (
        "--kxed-input-px-xs..xl",
        "Input --input-padding",
        "高度的 1/3",
    ),
];

/// 取值与 Mantine 不同或 Mantine 没有对应物的变量，`(kxed 变量, 原因)`。
pub const UNMAPPED: &[(&str, &str)] = &[
    (
        "--kxed-font",
        "只用系统字体、不打包字体文件；Mantine 的系统字体栈原样保留顺序，在 BlinkMacSystemFont 之后插入中文回退（PingFang SC、Microsoft YaHei 等）",
    ),
    ("--kxed-font-size-2xs", "计数徽标用的 11px，Mantine 没有"),
    (
        "--kxed-space-half..8",
        "kxed 原有组件的 4px 阶梯，组件逐个移植后再收敛",
    ),
    (
        "--kxed-hit-min",
        "星级、树节点开关这类小件的 24px 点击区下限，Mantine 没有",
    ),
    (
        "--kxed-subtle / --kxed-readonly",
        "gray-1 / dark-5，kxed 自有的浅底与只读底",
    ),
    (
        "--kxed-surface-elevated",
        "浮层底色，Mantine 的 Popover 是 white / dark-6，Menu 是 white / dark-7",
    ),
    (
        "--kxed-table-head-bg",
        "表头底色，Mantine Table 表头没有底色",
    ),
    ("--kxed-border-hover", "悬停边框，Mantine 输入框悬停不变色"),
    ("--kxed-control-border-hover", "同上，层 1 删除"),
    ("--kxed-mark-bg", "Mark 底色 yellow-2 / yellow-5"),
    ("--kxed-z-*", "层级，层 0 不动"),
    ("--kxed-duration-* / --kxed-ease-*", "动效时长，层 0 不动"),
    ("--kxed-press-shift", "按下下移 1px，Mantine 全局 active 类"),
    ("--kxed-radius-pill", "胶囊形 999px"),
    ("--kxed-line-box-*", "kxed 排版辅助"),
    (
        "--kxed-popover-border",
        "浮层外框与菜单分隔线，取 Mantine Popover 内部的 gray-2 / dark-4",
    ),
    (
        "--kxed-loading-backdrop",
        "局部加载遮罩，取 Mantine LoadingOverlay 的 white / dark-5 75%",
    ),
];
