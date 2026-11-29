//! 高级分析图谱（漏斗、二维热力、桑基、箱线、气泡散点、原始 ECharts 雷达与 270° 指针仪表盘）及原生 Canvas 2D 页面热力图叠加层的实时交互示例。

use super::Demo;
use kxed::plugins::livecell::elements::{HtmlDiv, HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::json;

const FILE: &str = include_str!("sdui_charts.rs");

pub const DEMOS: &[Demo] = &[
    Demo::live("sdui/charts-advanced", FILE, || {
        ComponentBox::new(AdvancedCharts::default())
    }),
    Demo::live("sdui/heatmap-overlay", FILE, || {
        ComponentBox::new(HeatmapOverlayDemo::default())
    }),
];

// demo: sdui/charts-advanced
struct AdvancedCharts {
    picked_stage: String,
}

impl Default for AdvancedCharts {
    fn default() -> Self {
        Self {
            picked_stage: "点击漏斗任意阶段可实时回传服务端".to_owned(),
        }
    }
}

impl LiveComponent for AdvancedCharts {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "pick_funnel_stage" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let detail = match &event.operation {
            ComponentOperation::Call { params, .. } => params.first().unwrap_or(&event.payload),
            _ => &event.payload,
        };
        let name = detail["name"].as_str().unwrap_or("未知阶段");
        let val = detail["value"].as_f64().unwrap_or(0.0);
        self.picked_stage = format!("服务端已收到点击：{name}（{val:.0}）");
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let funnel = ChartWidget::funnel()
            .id("demo-funnel")
            .heading("转化漏斗")
            .description(self.picked_stage.clone())
            .on_click("pick_funnel_stage")
            .labels(["访问", "加购", "下单", "支付"])
            .series(ChartSeries::new("人数", [1000.0, 460.0, 210.0, 148.0]).color(Color::Primary));
        let heatmap = ChartWidget::heatmap()
            .id("demo-matrix-heatmap")
            .heading("时段活跃热力图")
            .labels(["00h", "06h", "12h", "18h"])
            .series(ChartSeries::new("周一", [12.0, 38.0, 88.0, 64.0]).color(Color::Success))
            .series(ChartSeries::new("周三", [16.0, 44.0, 96.0, 74.0]).color(Color::Success))
            .series(ChartSeries::new("周五", [22.0, 51.0, 84.0, 92.0]).color(Color::Success));
        let sankey = ChartWidget::sankey()
            .id("demo-sankey")
            .heading("用户路径流向（桑基图）")
            .column_span(2u8)
            .sankey_nodes([
                SankeyNode::new("search", "搜索入口")
                    .column(0)
                    .color(Color::Primary),
                SankeyNode::new("direct", "直接访问")
                    .column(0)
                    .color(Color::Info),
                SankeyNode::new("docs", "文档阅读")
                    .column(1)
                    .color(Color::Success),
                SankeyNode::new("gallery", "组件体验")
                    .column(1)
                    .color(Color::Warning),
                SankeyNode::new("adopt", "接入项目")
                    .column(2)
                    .color(Color::Primary),
            ])
            .sankey_links([
                SankeyLink::new("search", "docs", 420.0),
                SankeyLink::new("search", "gallery", 180.0),
                SankeyLink::new("direct", "gallery", 260.0),
                SankeyLink::new("docs", "adopt", 290.0),
                SankeyLink::new("gallery", "adopt", 310.0),
            ]);
        let boxplot = ChartWidget::boxplot()
            .id("demo-boxplot")
            .heading("接口耗时分布（箱线图）")
            .y_axis_label("ms")
            .boxplot_groups([
                BoxplotGroup::from_samples("首页", &[12.0, 15.0, 18.0, 21.0, 24.0, 62.0])
                    .expect("samples"),
                BoxplotGroup::from_samples("列表", &[28.0, 34.0, 39.0, 45.0, 52.0, 118.0])
                    .expect("samples"),
                BoxplotGroup::from_samples("支付", &[44.0, 52.0, 60.0, 68.0, 79.0])
                    .expect("samples"),
            ]);
        let scatter = ChartWidget::scatter()
            .id("demo-scatter")
            .heading("热点密度气泡（散点图）")
            .x_axis_label("X px")
            .y_axis_label("Y px")
            .inverse_y()
            .intensity_color()
            .scatter_series(ScatterSeries::new(
                "点击热点",
                [
                    ScatterPoint::new(220.0, 140.0).weight(82.0).label("主 CTA"),
                    ScatterPoint::new(560.0, 260.0)
                        .weight(46.0)
                        .label("定价卡片"),
                    ScatterPoint::new(900.0, 190.0)
                        .weight(64.0)
                        .label("快速上手"),
                    ScatterPoint::new(420.0, 480.0)
                        .weight(28.0)
                        .label("文档入口"),
                ],
            ));
        let radar = ChartWidget::echarts(json!({
            "tooltip": { "trigger": "item" },
            "radar": {
                "indicator": [
                    { "name": "吞吐", "max": 100 },
                    { "name": "首屏", "max": 100 },
                    { "name": "类型安全", "max": 100 },
                    { "name": "内存", "max": 100 },
                    { "name": "扩展性", "max": 100 }
                ]
            },
            "series": [{
                "type": "radar",
                "areaStyle": { "opacity": 0.22 },
                "data": [{ "value": [94, 92, 98, 90, 95], "name": "kxed" }]
            }]
        }))
        .id("demo-radar")
        .heading("多维评分（原始 ECharts 选项）");
        let needle = GaugeChart::make(76.0)
            .id("demo-needle-gauge")
            .heading("集群负载（270° 指针仪表盘）")
            .unit("%")
            .sweep(GaugeSweep::ThreeQuarter)
            .indicator(GaugeIndicator::Needle)
            .threshold(0.0, Color::Success)
            .threshold(65.0, Color::Warning)
            .threshold(85.0, Color::Danger);
        ctx.render(
            Widgets::make()
                .widget(funnel)
                .widget(heatmap)
                .widget(sankey)
                .widget(boxplot)
                .widget(scatter)
                .widget(radar)
                .widget(needle),
        )
    }
}
// end

// demo: sdui/heatmap-overlay
struct HeatmapOverlayDemo {
    mode: HeatmapOverlayMode,
    picked: String,
}

impl Default for HeatmapOverlayDemo {
    fn default() -> Self {
        Self {
            mode: HeatmapOverlayMode::Click,
            picked: "点击任意热点可回传原始坐标与命中次数".to_owned(),
        }
    }
}

impl LiveComponent for HeatmapOverlayDemo {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "overlay_mode_click" => self.mode = HeatmapOverlayMode::Click,
            "overlay_mode_reach" => self.mode = HeatmapOverlayMode::Reach,
            "inspect_overlay_point" => {
                let detail = match &event.operation {
                    ComponentOperation::Call { params, .. } => {
                        params.first().unwrap_or(&event.payload)
                    }
                    _ => &event.payload,
                };
                let label = detail["label"].as_str().unwrap_or("未命名区域");
                let count = detail["count"].as_f64().unwrap_or(0.0);
                let x = detail["x"].as_f64().unwrap_or(0.0);
                let y = detail["y"].as_f64().unwrap_or(0.0);
                self.picked = format!("命中热点：{label}（{count:.0} 次，坐标 {x:.0}, {y:.0}）");
            }
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let click_btn = if self.mode == HeatmapOverlayMode::Click {
            Action::make("overlay_mode_click")
                .label("点击径向热力")
                .primary()
        } else {
            Action::make("overlay_mode_click")
                .label("点击径向热力")
                .outlined()
        };
        let reach_btn = if self.mode == HeatmapOverlayMode::Reach {
            Action::make("overlay_mode_reach")
                .label("滚动触达热力带")
                .primary()
        } else {
            Action::make("overlay_mode_reach")
                .label("滚动触达热力带")
                .outlined()
        };
        let toolbar = HtmlDiv::new()
            .class("site-overlay-toolbar")
            .child(ctx.render(click_btn))
            .child(ctx.render(reach_btn))
            .child(
                HtmlSpan::new()
                    .class("site-overlay-status")
                    .child(Html::text(&self.picked))
                    .to_html(),
            )
            .to_html();
        let overlay = HeatmapOverlay::make("demo-page-heatmap")
            .heading("页面热力图叠加层（原生 Canvas 2D，零第三方依赖）")
            .mode(self.mode)
            .viewport(1280, 680)
            .palette(HeatmapPalette::Thermal)
            .radius(28.0)
            .fold_y(420)
            .on_point_click("inspect_overlay_point")
            .points([
                HeatmapPoint::new(260.0, 150.0, 96.0).label("主按钮：立即开始"),
                HeatmapPoint::new(290.0, 168.0, 74.0).label("主按钮周边"),
                HeatmapPoint::new(620.0, 210.0, 68.0).label("在线组件体验"),
                HeatmapPoint::new(980.0, 110.0, 52.0).label("顶栏搜索框"),
                HeatmapPoint::new(410.0, 350.0, 84.0).label("架构图放大"),
                HeatmapPoint::new(820.0, 390.0, 44.0).label("示例代码复制"),
                HeatmapPoint::new(560.0, 540.0, 32.0).label("首屏下方卡片"),
            ])
            .segments([
                ReachSegment::new(0.0, 170.0, 100.0).label("首屏导航与主视觉"),
                ReachSegment::new(170.0, 340.0, 86.0).label("核心特性区"),
                ReachSegment::new(340.0, 420.0, 72.0).label("首屏折线"),
                ReachSegment::new(420.0, 560.0, 49.0).label("深度能力对比"),
                ReachSegment::new(560.0, 680.0, 28.0).label("页脚入口"),
            ]);
        Html::fragment([toolbar, ctx.render(overlay)])
    }
}
// end
