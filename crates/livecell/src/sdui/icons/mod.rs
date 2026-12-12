//! 统一线性图标包（Lucide 24×24 网格，1.75px 圆头描边，零外部依赖）。
//! 框架内置组件与业务页面共用同一套视觉语言，可通过函数（如 `icons::eye()`）或名称（`icons::by_name("users")`）获取。

mod actions;
mod business;
mod editor;
mod navigation;

pub use actions::*;
pub use business::*;
pub use editor::*;
pub use navigation::*;

use crate::{PreEscaped, RenderSink, RenderSsr};

pub(crate) fn render(body: &str) -> PreEscaped<String> {
    PreEscaped(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{body}</svg>"
    ))
}

pub(crate) fn render_with_class(body: &str, class: &str) -> PreEscaped<String> {
    PreEscaped(format!(
        "<svg class=\"{class}\" viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{body}</svg>"
    ))
}

pub(crate) fn render_filled(body: &str) -> PreEscaped<String> {
    PreEscaped(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"currentColor\" aria-hidden=\"true\">{body}</svg>"
    ))
}

/// 内置线性图标枚举（Lucide 24×24 网格），可经 [`IntoIcon`] 与自定义 [`Html`] 互换传入各组件 `.icon(...)`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    // actions
    Eye,
    EyeOff,
    Search,
    Plus,
    Minus,
    X,
    Check,
    Copy,
    CheckCircle,
    XCircle,
    AlertTriangle,
    Info,
    HelpCircle,
    Image,
    Edit,
    Trash,
    Download,
    Upload,
    Refresh,
    Filter,
    Sliders,
    Settings,
    MoreHorizontal,
    MoreVertical,
    ExternalLink,
    Link,
    Lock,
    Unlock,
    Key,
    Pin,
    PinOff,
    // business
    User,
    Users,
    UserPlus,
    Shield,
    ShieldCheck,
    Building,
    Briefcase,
    Package,
    ShoppingCart,
    CreditCard,
    Wallet,
    Tag,
    Bell,
    Mail,
    MessageSquare,
    Phone,
    Globe,
    Clock,
    Calendar,
    Sun,
    Moon,
    Monitor,
    ToggleLeft,
    ToggleRight,
    Sparkles,
    Zap,
    Grid,
    List,
    Table,
    Receipt,
    Truck,
    Ticket,
    Circle,
    // navigation
    ChevronUp,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronsLeft,
    ChevronsRight,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Menu,
    Home,
    LayoutDashboard,
    PanelLeft,
    Layers,
    Folder,
    FileText,
    ClipboardList,
    Database,
    Server,
    Cpu,
    Activity,
    BarChart,
    PieChart,
    TrendingUp,
    AppLauncher,
    // editor
    Bold,
    Italic,
    Strikethrough,
    Heading,
    Quote,
    Code,
    ListOrdered,
    Undo,
    Redo,
    IndentIncrease,
    IndentDecrease,
    Paperclip,
}

impl Icon {
    /// 图标的 kebab-case 规范名（与 [`by_name`] 一致）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eye => "eye",
            Self::EyeOff => "eye-off",
            Self::Search => "search",
            Self::Plus => "plus",
            Self::Minus => "minus",
            Self::X => "x",
            Self::Check => "check",
            Self::Copy => "copy",
            Self::CheckCircle => "check-circle",
            Self::XCircle => "x-circle",
            Self::AlertTriangle => "alert-triangle",
            Self::Info => "info",
            Self::HelpCircle => "help-circle",
            Self::Image => "image",
            Self::Edit => "edit",
            Self::Trash => "trash",
            Self::Download => "download",
            Self::Upload => "upload",
            Self::Refresh => "refresh",
            Self::Filter => "filter",
            Self::Sliders => "sliders",
            Self::Settings => "settings",
            Self::MoreHorizontal => "more-horizontal",
            Self::MoreVertical => "more-vertical",
            Self::ExternalLink => "external-link",
            Self::Link => "link",
            Self::Lock => "lock",
            Self::Unlock => "unlock",
            Self::Key => "key",
            Self::Pin => "pin",
            Self::PinOff => "pin-off",
            Self::User => "user",
            Self::Users => "users",
            Self::UserPlus => "user-plus",
            Self::Shield => "shield",
            Self::ShieldCheck => "shield-check",
            Self::Building => "building",
            Self::Briefcase => "briefcase",
            Self::Package => "package",
            Self::ShoppingCart => "shopping-cart",
            Self::CreditCard => "credit-card",
            Self::Wallet => "wallet",
            Self::Tag => "tag",
            Self::Bell => "bell",
            Self::Mail => "mail",
            Self::MessageSquare => "message-square",
            Self::Phone => "phone",
            Self::Globe => "globe",
            Self::Clock => "clock",
            Self::Calendar => "calendar",
            Self::Sun => "sun",
            Self::Moon => "moon",
            Self::Monitor => "monitor",
            Self::ToggleLeft => "toggle-left",
            Self::ToggleRight => "toggle-right",
            Self::Sparkles => "sparkles",
            Self::Zap => "zap",
            Self::Grid => "grid",
            Self::List => "list",
            Self::Table => "table",
            Self::Receipt => "receipt",
            Self::Truck => "truck",
            Self::Ticket => "ticket",
            Self::Circle => "circle",
            Self::ChevronUp => "chevron-up",
            Self::ChevronDown => "chevron-down",
            Self::ChevronLeft => "chevron-left",
            Self::ChevronRight => "chevron-right",
            Self::ChevronsLeft => "chevrons-left",
            Self::ChevronsRight => "chevrons-right",
            Self::ArrowUp => "arrow-up",
            Self::ArrowDown => "arrow-down",
            Self::ArrowLeft => "arrow-left",
            Self::ArrowRight => "arrow-right",
            Self::Menu => "menu",
            Self::Home => "home",
            Self::LayoutDashboard => "layout-dashboard",
            Self::PanelLeft => "panel-left",
            Self::Layers => "layers",
            Self::Folder => "folder",
            Self::FileText => "file-text",
            Self::ClipboardList => "clipboard-list",
            Self::Database => "database",
            Self::Server => "server",
            Self::Cpu => "cpu",
            Self::Activity => "activity",
            Self::BarChart => "bar-chart",
            Self::PieChart => "pie-chart",
            Self::TrendingUp => "trending-up",
            Self::AppLauncher => "app-launcher",
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Strikethrough => "strikethrough",
            Self::Heading => "heading",
            Self::Quote => "quote",
            Self::Code => "code",
            Self::ListOrdered => "list-ordered",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::IndentIncrease => "indent-increase",
            Self::IndentDecrease => "indent-decrease",
            Self::Paperclip => "paperclip",
        }
    }

    /// 渲染为统一 24×24 描边 SVG `PreEscaped<String>`。
    pub fn to_html(self) -> PreEscaped<String> {
        by_name(self.as_str()).expect("every Icon variant maps to a built-in SVG")
    }
}

impl RenderSsr for Icon {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.to_html().render_to(sink);
    }
}

impl From<Icon> for PreEscaped<String> {
    fn from(icon: Icon) -> Self {
        icon.to_html()
    }
}

/// 统一的图标输入转换：同时接受内置 [`Icon`] 枚举与自定义 SVG `PreEscaped<String>` / `String`。
pub trait IntoIcon {
    fn into_icon(self) -> PreEscaped<String>;
}

impl IntoIcon for Icon {
    fn into_icon(self) -> PreEscaped<String> {
        self.to_html()
    }
}

impl IntoIcon for PreEscaped<String> {
    fn into_icon(self) -> PreEscaped<String> {
        self
    }
}

impl IntoIcon for PreEscaped<&'static str> {
    fn into_icon(self) -> PreEscaped<String> {
        PreEscaped(self.0.to_owned())
    }
}

impl IntoIcon for String {
    fn into_icon(self) -> PreEscaped<String> {
        PreEscaped(self)
    }
}

#[cfg(feature = "sdui")]
impl crate::sdui::schema::IntoClosure<PreEscaped<String>> for Icon {
    fn into_closure(self) -> crate::sdui::schema::Closure<PreEscaped<String>> {
        crate::sdui::schema::Closure::value(self.to_html())
    }
}

/// 按 kebab-case 名称查找内置图标（例如 `"users"`、`"eye-off"`、`"layout-dashboard"`）。
pub fn by_name(name: &str) -> Option<PreEscaped<String>> {
    if matches!(name, "app-launcher" | "launcher") {
        return Some(navigation::app_launcher());
    }
    actions::lookup(name)
        .or_else(|| navigation::lookup(name))
        .or_else(|| business::lookup(name))
        .or_else(|| editor::lookup(name))
        .map(render)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_render_consistent_lucide_svg_and_lookup_by_name() {
        let html = eye().0;
        assert!(html.contains("viewBox=\"0 0 24 24\""));
        assert!(html.contains("stroke-width=\"1.75\""));
        assert!(html.contains("aria-hidden=\"true\""));
        assert_eq!(by_name("eye").unwrap().0, html);
        assert!(by_name("eye-off").is_some());
        assert!(by_name("layout-dashboard").is_some());
        assert!(by_name("users").is_some());
        assert_eq!(by_name("bold").unwrap().0, bold().0);
        assert!(by_name("italic").is_some());
        assert!(by_name("strikethrough").is_some());
        assert!(by_name("heading").is_some());
        assert!(by_name("quote").is_some());
        assert!(by_name("code").is_some());
        assert!(by_name("list-ordered").is_some());
        assert!(by_name("undo").is_some());
        assert!(by_name("redo").is_some());
        assert!(by_name("indent-increase").is_some());
        assert!(by_name("indent-decrease").is_some());
        assert!(by_name("paperclip").is_some());
        let launcher = app_launcher().0;
        assert!(launcher.contains("viewBox=\"0 0 24 24\""));
        assert!(launcher.contains("fill=\"currentColor\""));
        assert!(launcher.contains("aria-hidden=\"true\""));
        assert_eq!(launcher.matches("<circle ").count(), 9);
        assert_eq!(Icon::AppLauncher.as_str(), "app-launcher");
        assert_eq!(Icon::AppLauncher.to_html().0, launcher);
        assert_eq!(by_name("app-launcher").unwrap().0, launcher);
        assert!(by_name("unknown-icon-xyz").is_none());
    }
}
