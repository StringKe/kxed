//! 全组件展示页目录：将全部 SDUI 与 Livecell 交互示例按业务域分为 6 大类，一页集中预览并支持按类筛选与跳转文档。

pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub items: &'static [Item],
}

pub struct Item {
    pub id: &'static str,
    pub demo: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    pub doc_route: &'static str,
    pub wide: bool,
}

impl Item {
    const fn card(
        id: &'static str,
        demo: &'static str,
        title: &'static str,
        note: &'static str,
        doc_route: &'static str,
    ) -> Self {
        Self {
            id,
            demo,
            title,
            note,
            doc_route,
            wide: false,
        }
    }

    const fn wide(
        id: &'static str,
        demo: &'static str,
        title: &'static str,
        note: &'static str,
        doc_route: &'static str,
    ) -> Self {
        Self {
            id,
            demo,
            title,
            note,
            doc_route,
            wide: true,
        }
    }
}

const DASH: &str = "/docs/reference/sdui/details-dashboards";
const TABLES: &str = "/docs/reference/sdui/tables";
const TREES: &str = "/docs/reference/sdui/trees";
const DISPLAY: &str = "/docs/reference/sdui/data-display";
const FEEDBACK: &str = "/docs/reference/sdui/feedback";
const SELECTORS: &str = "/docs/reference/sdui/selectors";
const ACTIONS: &str = "/docs/reference/sdui/forms-actions";
const OVERLAYS: &str = "/docs/reference/sdui/overlays";

pub const GROUPS: &[Group] = &[
    Group {
        id: "charts",
        title: "图表与热力图",
        summary: "全部卡片级图表由 Apache ECharts 6.1.0 按需驱动并跟随暗色主题，页面点击与触达热力图由零依赖原生 Canvas 2D 绘制。",
        items: &[
            Item::wide("dashboard-widgets", "sdui/dashboard", "统计卡、柱状图与折线图", "StatWidget 行内 Sparkline 与 ChartWidget（Bar / Line）同屏联动。", DASH),
            Item::card("gauge-chart", "sdui/gauge", "阈值半圆仪表盘（GaugeChart）", "按阈值区间动态变色，附带 role=\"meter\" 无障碍语义。", DASH),
            Item::wide("advanced-charts", "sdui/charts-advanced", "漏斗、二维热力、桑基、箱线、气泡散点、雷达与指针表盘", "覆盖 7 种高级分析图谱，点击漏斗阶段可实时回传服务端。", DASH),
            Item::wide("heatmap-overlay", "sdui/heatmap-overlay", "页面热力图叠加层（HeatmapOverlay）", "支持点击径向热力与滚动触达色带一键切换、透明度调节与热点坐标回传。", DASH),
        ],
    },
    Group {
        id: "data",
        title: "表格、树与只读详情",
        summary: "支持搜索、排序、筛选、分页、树形多选、键值详情列表与结构化 JSON 检视。",
        items: &[
            Item::wide("data-table", "sdui/table", "交互数据表格（Table）", "支持关键字检索、列排序、勾选批量动作与服务端重绘。", TABLES),
            Item::card("pagination", "sdui/pagination", "独立分页器（Pagination）", "页码切换、每页条数与总数展示。", TABLES),
            Item::wide("infolist", "sdui/infolist", "只读详情列表（Infolist）", "嵌套路径读取、货币格式、一键复制与列表截断。", DASH),
            Item::card("tree", "sdui/tree", "层级树（Tree）", "节点展开收起与多级勾选状态同步。", TREES),
            Item::card("tree-select", "sdui/tree-select", "下拉树选择（TreeSelect）", "树形节点单选/多选与已选标签。", TREES),
        ],
    },
    Group {
        id: "display",
        title: "数据展示与状态反馈",
        summary: "徽标、标签、卡片外观层级、头像媒体、进度指示、时间轴、JSON 树与各类反馈态。",
        items: &[
            Item::card("badges-tags", "sdui/badges", "徽标、标签、高亮与快捷键", "Badge、Tag、Code、Highlight、Kbd 与 Spoiler。", DISPLAY),
            Item::card("card-container", "sdui/card", "标准卡片（Card）", "页头标题、右上角状态槽与底栏动作。", DISPLAY),
            Item::card("media", "sdui/media", "头像、头像组与图片（Avatar / Image）", "自动缩写占位、叠放上限与响应式缩放。", DISPLAY),
            Item::card("progress", "sdui/progress", "条形、环形、半圆进度与加载指示", "Progress、RingProgress、SemiCircleProgress 与 Spin。", FEEDBACK),
            Item::wide("feedback", "sdui/feedback", "提示横幅、空状态、骨架屏与结果页", "Alert、EmptyState、Skeleton 与 ResultView。", FEEDBACK),
            Item::card("timeline", "sdui/timeline", "时间轴（Timeline）", "记录按时间顺序与语义状态色纵向排列。", DISPLAY),
            Item::card("json-view", "sdui/json-view", "结构化 JSON 树（JsonView）", "可展开折叠并带节点路径一键复制。", DISPLAY),
            Item::wide("surfaces", "sdui/surfaces", "容器外观层级（Surface）", "Auto 防套娃嵌套、Card、Filled 与 Plain。", "/docs/reference/sdui/design-system"),
        ],
    },
    Group {
        id: "fields",
        title: "表单字段与实时校验",
        summary: "全部表单字段服务端声明，支持实时联动、掩码输入、日期区间与声明式规则校验。",
        items: &[
            Item::card("basic-inputs", "sdui/inputs", "文本、数字、密码与多行输入", "TextInput、NumberInput、Textarea 与前缀后缀提示。", "/docs/reference/sdui/schema-evaluation"),
            Item::card("live-field", "sdui/live-field", "实时服务端联动字段（live）", "输入停顿后自动回传服务端计算派生结果。", "/docs/reference/sdui/field-events"),
            Item::wide("choices", "sdui/choices", "下拉、单选、复选组与开关", "Select（可搜索）、CheckboxList、Radio 与 Toggle。", SELECTORS),
            Item::card("pin-and-mask", "sdui/pin-and-mask", "验证码与格式掩码（PinInput / MaskInput）", "分格验证码输入与固定模板手机号掩码。", SELECTORS),
            Item::card("rating-segmented-chip", "sdui/rating-segmented-chip", "评分、分段器与选项胶囊", "Rating、SegmentedControl、Chip 与 ChipGroup。", SELECTORS),
            Item::wide("dates", "sdui/dates", "日期、时间、区间与取色器", "DatePicker、DateTimePicker、TimePicker、RangePicker 与 ColorPicker。", SELECTORS),
            Item::card("tags-input", "sdui/tags", "多标签输入（TagsInput）", "回车新增标签、去重与点击删除。", SELECTORS),
            Item::card("validation", "sdui/validation", "服务端规则校验（Rule）", "提交时逐字段回显错误信息并保留已填输入。", "/docs/reference/sdui/validation-submit"),
        ],
    },
    Group {
        id: "editors",
        title: "高级选择器、编辑器与上传",
        summary: "级联选择、穿梭框、@ 提及、自动补全、富文本/代码/Markdown 编辑器与流式上传。",
        items: &[
            Item::wide("advanced-pickers", "sdui/pickers", "级联、穿梭框、提及与自动补全", "Cascader、Transfer、Mentions 与 Autocomplete。", SELECTORS),
            Item::wide("editors", "sdui/editors", "富文本、代码高亮与 Markdown 编辑器", "RichText（自动防 XSS）、CodeEditor 与 MarkdownEditor。", "/docs/reference/sdui/editor-fields"),
            Item::wide("file-upload", "livecell/upload", "文件流式上传（FileUpload）", "带进度回传与类型大小校验的原生上传组件。", "/docs/reference/livecell"),
        ],
    },
    Group {
        id: "layout",
        title: "布局、动作与浮层",
        summary: "折叠面板、选项卡、分步向导、按钮组、通知、模态框、抽屉、二次确认与菜单。",
        items: &[
            Item::card("buttons", "sdui/buttons", "按钮与按钮组（Button / FusedGroup）", "Primary、Outlined、Ghost 与危险语义变体。", ACTIONS),
            Item::card("notify", "sdui/notify", "即时通知（Notification）", "服务端处理动作后弹出全局浮层提示。", "/docs/reference/livecell/notifications"),
            Item::card("collapse", "sdui/collapse", "折叠面板（Collapse）", "手风琴内容展开收起。", ACTIONS),
            Item::card("tabs", "sdui/tabs", "选项卡（Tabs）", "无刷新切换面板内容。", ACTIONS),
            Item::wide("steps", "sdui/steps", "分步向导与流程条（Wizard / FlowSteps）", "分步填表与只读阶段指示条。", ACTIONS),
            Item::card("modal", "sdui/modal", "确认模态框（Modal）", "危险操作前弹出模态框并回传服务端确认。", OVERLAYS),
            Item::card("drawer", "sdui/drawer", "侧边抽屉（Drawer）", "侧滑抽屉承载独立表单而不打断主页面上下文。", OVERLAYS),
            Item::card("popconfirm", "sdui/popconfirm", "气泡二次确认（Popconfirm）", "轻量级就地确认浮层。", OVERLAYS),
            Item::card("tooltip-menu", "sdui/tooltip", "提示与悬浮卡片（Tooltip / Popover / HoverCard）", "轻量文字提示与富内容气泡卡片。", OVERLAYS),
            Item::card("menu", "sdui/menu", "下拉菜单（Menu）", "支持键盘上下键导航与分组分隔线。", OVERLAYS),
        ],
    },
];

pub fn all_demo_names() -> Vec<&'static str> {
    GROUPS
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.demo))
        .collect()
}

pub fn total_count() -> usize {
    GROUPS.iter().map(|group| group.items.len()).sum()
}
