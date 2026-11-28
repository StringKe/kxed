//! 顶栏、左栏分区、提示框与能力卡片用到的线性图标，统一 24×24 网格与 2px 圆端描边，颜色跟随 currentColor。

macro_rules! line_icon {
    ($shapes:literal) => {
        concat!(
            "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">",
            $shapes,
            "</svg>"
        )
    };
}

pub const MENU: &str = line_icon!("<path d=\"M4 6h16M4 12h16M4 18h16\"/>");
pub const CLOSE: &str = line_icon!("<path d=\"M6 6l12 12M18 6L6 18\"/>");
pub const SEARCH: &str =
    line_icon!("<circle cx=\"11\" cy=\"11\" r=\"7\"/><path d=\"M20 20l-3.5-3.5\"/>");
pub const ZOOM_IN: &str =
    line_icon!("<circle cx=\"11\" cy=\"11\" r=\"7\"/><path d=\"M20 20l-3.5-3.5M11 8v6M8 11h6\"/>");
pub const SUN: &str = line_icon!(
    "<circle cx=\"12\" cy=\"12\" r=\"4\"/><path d=\"M3 12h1m8 -9v1m8 8h1m-9 8v1m-6.4 -15.4l.7 .7m12.1 -.7l-.7 .7m0 11.4l.7 .7m-12.1 -.7l-.7 .7\"/>"
);
pub const MOON: &str = line_icon!(
    "<path d=\"M12 3c.132 0 .263 0 .393 0a7.5 7.5 0 0 0 7.92 12.446a9 9 0 1 1 -8.313 -12.454z\"/>"
);
pub const DESKTOP: &str = line_icon!(
    "<path d=\"M3 5a1 1 0 0 1 1 -1h16a1 1 0 0 1 1 1v10a1 1 0 0 1 -1 1h-16a1 1 0 0 1 -1 -1z\"/><path d=\"M7 20h10\"/><path d=\"M9 16v4\"/><path d=\"M15 16v4\"/>"
);
pub const ARROW_LEFT: &str = line_icon!("<path d=\"M15 6l-6 6 6 6\"/>");
pub const ARROW_RIGHT: &str = line_icon!("<path d=\"M9 6l6 6-6 6\"/>");
pub const CHEVRON_DOWN: &str = line_icon!("<polyline points=\"6 9 12 15 18 9\"/>");
pub const EDIT: &str =
    line_icon!("<path d=\"M12 20h9\"/><path d=\"M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z\"/>");

pub const COMPASS: &str = line_icon!(
    "<circle cx=\"12\" cy=\"12\" r=\"9\"/><polygon points=\"16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76\"/>"
);
pub const BOOK: &str = line_icon!(
    "<path d=\"M4 19.5A2.5 2.5 0 0 1 6.5 17H20\"/><path d=\"M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z\"/>"
);
pub const LAYERS: &str = line_icon!(
    "<polygon points=\"12 2 2 7 12 12 22 7 12 2\"/><polyline points=\"2 17 12 22 22 17\"/><polyline points=\"2 12 12 17 22 12\"/>"
);
pub const TERMINAL: &str = line_icon!(
    "<polyline points=\"4 17 10 11 4 5\"/><line x1=\"12\" y1=\"19\" x2=\"20\" y2=\"19\"/>"
);
pub const CPU: &str = line_icon!(
    "<rect x=\"4\" y=\"4\" width=\"16\" height=\"16\" rx=\"2\"/><rect x=\"9\" y=\"9\" width=\"6\" height=\"6\"/><path d=\"M9 1v3M15 1v3M9 20v3M15 20v3M20 9h3M20 14h3M1 9h3M1 14h3\"/>"
);
pub const HELP: &str = line_icon!(
    "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3\"/><path d=\"M12 17h.01\"/>"
);

pub const GLOBE: &str = line_icon!(
    "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M3 12h18\"/><path d=\"M12 3a14 14 0 0 1 0 18a14 14 0 0 1 0 -18\"/>"
);
pub const CLOCK: &str =
    line_icon!("<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 7v5l3 2\"/>");
pub const DATABASE: &str = line_icon!(
    "<ellipse cx=\"12\" cy=\"5.5\" rx=\"8\" ry=\"3\"/><path d=\"M4 5.5v13c0 1.7 3.6 3 8 3s8 -1.3 8 -3v-13\"/><path d=\"M4 12c0 1.7 3.6 3 8 3s8 -1.3 8 -3\"/>"
);
pub const LAYOUT: &str = line_icon!(
    "<rect x=\"3\" y=\"4\" width=\"18\" height=\"16\" rx=\"2\"/><path d=\"M3 9h18\"/><path d=\"M9 9v11\"/>"
);
pub const SHIELD: &str = line_icon!(
    "<path d=\"M12 3l8 3v6c0 4.5 -3.2 7.9 -8 9c-4.8 -1.1 -8 -4.5 -8 -9v-6z\"/><path d=\"M9 12l2 2l4 -4\"/>"
);
pub const SERVER: &str = line_icon!(
    "<rect x=\"3\" y=\"4\" width=\"18\" height=\"6\" rx=\"1.5\"/><rect x=\"3\" y=\"14\" width=\"18\" height=\"6\" rx=\"1.5\"/><path d=\"M7 7h.01M7 17h.01\"/>"
);

pub const INFO: &str = line_icon!(
    "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 16v-4\"/><path d=\"M12 8h.01\"/>"
);
pub const BULB: &str = line_icon!(
    "<path d=\"M9 18h6\"/><path d=\"M10 22h4\"/><path d=\"M15.09 14c.18-.98.65-1.74 1.41-2.5A6 6 0 1 0 7.5 11.5c.76.76 1.23 1.52 1.41 2.5\"/>"
);
pub const ALERT_CIRCLE: &str = line_icon!(
    "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 8v4\"/><path d=\"M12 16h.01\"/>"
);
pub const ALERT_TRIANGLE: &str = line_icon!(
    "<path d=\"M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z\"/><path d=\"M12 9v4\"/><path d=\"M12 17h.01\"/>"
);
pub const ALERT_OCTAGON: &str = line_icon!(
    "<polygon points=\"7.86 2 16.14 2 22 7.86 22 16.14 16.14 22 7.86 22 2 16.14 2 7.86 7.86 2\"/><path d=\"M12 8v4\"/><path d=\"M12 16h.01\"/>"
);

pub const GITHUB: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"currentColor\" aria-hidden=\"true\"><path d=\"M12 2C6.48 2 2 6.58 2 12.26c0 4.53 2.87 8.37 6.84 9.73.5.09.68-.22.68-.49 0-.24-.01-.88-.01-1.73-2.78.62-3.37-1.37-3.37-1.37-.45-1.18-1.11-1.5-1.11-1.5-.91-.64.07-.62.07-.62 1 .07 1.53 1.06 1.53 1.06.89 1.57 2.34 1.12 2.91.85.09-.66.35-1.12.63-1.37-2.22-.26-4.56-1.14-4.56-5.07 0-1.12.39-2.04 1.03-2.76-.1-.26-.45-1.3.1-2.71 0 0 .84-.28 2.75 1.05A9.36 9.36 0 0 1 12 6.84c.85 0 1.71.12 2.51.34 1.91-1.33 2.75-1.05 2.75-1.05.55 1.41.2 2.45.1 2.71.64.72 1.03 1.64 1.03 2.76 0 3.94-2.34 4.81-4.57 5.06.36.32.68.94.68 1.9 0 1.37-.01 2.47-.01 2.81 0 .27.18.59.69.49A10.1 10.1 0 0 0 22 12.26C22 6.58 17.52 2 12 2z\"/></svg>";
