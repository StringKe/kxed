use super::by_name;
use crate::{PreEscaped, RenderSink, RenderSsr};

/// 基于 Lucide 24×24 网格的内置线性图标。组件的 `.icon(...)` 通过 [`IntoIcon`] 接受内置图标或用 [`PreEscaped`] 包装的自定义 SVG。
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
    ArrowLeftToLine,
    ArrowRightToLine,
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
            Self::ArrowLeftToLine => "arrow-left-to-line",
            Self::ArrowRightToLine => "arrow-right-to-line",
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
