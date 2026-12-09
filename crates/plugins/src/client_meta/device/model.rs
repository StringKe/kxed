//! 设备识别结果与设备分类枚举。

use serde::{Deserialize, Serialize};

/// 识别出的终端设备形态分类。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeviceKind {
    Desktop,
    Smartphone,
    Tablet,
    Bot,
    Console,
    Tv,
    Wearable,
    #[default]
    Unknown,
}

impl DeviceKind {
    /// 返回稳定的小写蛇形字符串表示。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Smartphone => "smartphone",
            Self::Tablet => "tablet",
            Self::Bot => "bot",
            Self::Console => "console",
            Self::Tv => "tv",
            Self::Wearable => "wearable",
            Self::Unknown => "unknown",
        }
    }
}

/// 单次 User-Agent 与 Client Hints 融合识别的设备画像结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DeviceInfo {
    /// 设备形态分类。
    pub device_type: DeviceKind,
    /// 设备品牌（如 `Apple`、`Huawei`、`Xiaomi`、`OPPO`、`vivo`）。
    pub brand: Option<String>,
    /// 设备型号（如 `iPhone`、`23116PN5BC`、`ALN-AL00`）。
    pub model: Option<String>,
    /// 操作系统名称（如 `iOS`、`Android`、`HarmonyOS`、`Windows`、`macOS`）。
    pub os_name: Option<String>,
    /// 操作系统版本。
    pub os_version: Option<String>,
    /// 浏览器名称（如 `Chrome`、`Safari`、`Edge`、`Firefox`）。
    pub browser_name: Option<String>,
    /// 浏览器版本（开启 Client Hints 时优先取完整版本号）。
    pub browser_version: Option<String>,
    /// 排版引擎（如 `Blink`、`WebKit`、`Gecko`、`ArkWeb`）。
    pub engine: Option<String>,
    /// 宿主 App 名称（如 `WeChat`、`Alipay`、`Douyin`、`Xiaohongshu`、`Lark`）。
    pub app_name: Option<String>,
    /// 是否为爬虫、监控探针或自动化脚本客户端。
    pub is_bot: bool,
    /// 识别到的爬虫名称。
    pub bot_name: Option<String>,
    /// 是否为移动终端（手机、平板或显式声明移动态）。
    pub is_mobile: bool,
    /// 是否运行在 App 内嵌 WebView 中。
    pub is_webview: bool,
}

impl DeviceInfo {
    pub(crate) fn lookup_outcome(&self) -> &'static str {
        if self.is_bot {
            "bot"
        } else if self.device_type != DeviceKind::Unknown
            || self.os_name.is_some()
            || self.browser_name.is_some()
            || self.app_name.is_some()
        {
            "matched"
        } else {
            "unknown"
        }
    }
}
