//! `ai page plan`：按任务类型输出 Fly 页面选型依据、六项页面计划模板、四条简洁交互原则核对与源码拆分建议。

use super::docs::{enabled_livecell_features, version_source, version_status_text};
use crate::server::metrics::build_info::{KXED_VERSION, kxed_revision};
use kxed_core::AppErr;
use kxed_core::command::{JSON_OPTION, Output, ParsedArgs, usage_error};
use serde_json::json;

struct PlanTemplate {
    kind: &'static str,
    title: &'static str,
    primary_entry: &'static str,
    switch_when: &'static str,
    default_position: &'static str,
    state_and_order: &'static str,
    data_boundary: &'static str,
    usability_criteria: &'static str,
    gaps_and_questions: &'static str,
    source_layout: &'static str,
}

const TEMPLATES: &[PlanTemplate] = &[
    PlanTemplate {
        kind: "resource",
        title: "标准资源（列表 / 详情 / 编辑 / 动作）",
        primary_entry: "Panel / Cluster 下的 ResourceContract（ListPage + ViewPage + EditPage）",
        switch_when: "没有单条主对象、需要多个数据源共同支撑一个工作台任务时，换用 PageContract。",
        default_position: "保留已有资源、路由、父对象授权与列表返回条件（return_to）。",
        state_and_order: "列表突出主标识列（record_title）与状态，筛选变化回第一页；行动作默认平铺至多 3 个，其余收进「更多」。",
        data_boundary: "服务端强制租户与行级授权；写操作优先用 audit_entity() 开启自动审计；不向客户端下发未声明敏感字段。",
        usability_criteria: "列表进详情再返回保留筛选/排序/分页；空态、无匹配、无权、失败分别呈现；390px 窄屏保留主入口与可执行动作。",
        gaps_and_questions: "确认记录主标识、可编辑字段范围、是否允许删除及审计保留口径。",
        source_layout: "小资源单文件；大资源拆为 admin/<对象>/{mod,form,detail,table,relations,actions,tests}.rs。",
    },
    PlanTemplate {
        kind: "form",
        title: "新建与编辑表单",
        primary_entry: "共享 form()（差异小用操作条件），结构差异大用 form_for(FormScope::Create | Edit)；多步强依赖才用 Wizard",
        switch_when: "只改单个状态或少量字段且无需对照多组数据时，先看资源动作弹窗或 quick_edit。",
        default_position: "按一次操作分组：少于 7 项不分组，7–15 项加小标题，超过两屏拆 Section。",
        state_and_order: "默认单列，仅短且关联字段并排（Grid::make(1).columns_md(2)），长说明放网格外自然占整行；联动写清显示、必填、旧值、提交四件事。",
        data_boundary: "由 Dehydrator 按表单 Schema 过滤提交键；服务端校验权限与业务约束，保存前高危变更走 FormConfirm。",
        usability_criteria: "取消/返回不触发提交，未保存离开先确认；字段错误贴近控件，服务端错误在提交区上方；编辑回填与逆向切换正确。",
        gaps_and_questions: "确认隐藏字段旧值是清空、保留原值还是继续提交；确认异步选项失效时的提示与回退。",
        source_layout: "独立拆分到 admin/<对象>/form.rs，联动与校验单测放 tests.rs。",
    },
    PlanTemplate {
        kind: "detail",
        title: "只读详情与关联记录",
        primary_entry: "简单对象用 infolist()，有阅读重点与分组用 detail() + record_heading + detail_fields()；单张子列表用 embedded_relations",
        switch_when: "同一主题需要混排摘要与多张独立互动表且超出标准宿主时，先评估 PageContract 或 resource_page_override。",
        default_position: "只读资源无需捏造编辑表单；在既有资源上扩展 detail() 与 detail_fields()，保留已有记录入口。",
        state_and_order: "第一屏直接回答主判断（标识、结果、原因、允许动作），判定依据次之，原始参数按需展开；关联表按需加载。",
        data_boundary: "所有表单外读取键必须在 detail_fields() 显式声明；脱敏、翻译与汇总由服务层投影提供，不把整条记录传前端。",
        usability_criteria: "真/假、真实 0 值与缺失值清晰区分（绝不把缺失布尔当成「否」）；多表分页与错误重试互相隔离。",
        gaps_and_questions: "确认第一屏最关键的判断字段、摘要统计口径与时间范围，以及无权区块是否隐藏。",
        source_layout: "独立拆分到 admin/<对象>/detail.rs 与 relations.rs，投影与渲染对照测试放 tests.rs。",
    },
    PlanTemplate {
        kind: "action",
        title: "状态变更、确认弹窗与批量动作",
        primary_entry: "指定页面/记录/批量作用域的 ResourceAction（弹窗、Popconfirm、quick_edit、with_preview）",
        switch_when: "需要对照多组数据、编辑长集合或 10+ 控件时，优先独立编辑页或抽屉，不硬塞窄弹窗。",
        default_position: "挂载在目标资源的页头、行内或批量工具栏；行内开关/下拉与动作确认保持单一事实源。",
        state_and_order: "按可逆性与影响面定摩擦：不可逆/批量高危操作用 Popconfirm 或 with_preview() 两步预演；成功后刷新受影响区块。",
        data_boundary: "弹窗输入与目标记录分开读取；服务端逐条复核当前对象状态、权限与幂等性，拒绝仅靠前端隐藏按钮。",
        usability_criteria: "成功提示以服务真实返回为准（禁止假成功）；失败保留可恢复输入并可重试；取消不改变任何对象。",
        gaps_and_questions: "确认动作幂等键、失败后的部分成功策略，以及成功后需要联动刷新的摘要或关联表。",
        source_layout: "独立拆分到 admin/<对象>/actions.rs，覆盖成功、失败、取消、撤权四类测试。",
    },
    PlanTemplate {
        kind: "page",
        title: "自定义配置页与多区块工作台",
        primary_entry: "PageContract 组合 PageTabs + FlyForm + FlyTable + PageBody（简单元数据配置先看 SettingsPage<T>）",
        switch_when: "若本质是单主对象的 CRUD 与详情，回到 ResourceContract。",
        default_position: "注册到 Panel，保持与资源页一致的页头、边距与 3 键平铺上限。",
        state_and_order: "顶部无外框 PageTabs 同步 URL 维度（单维度调 without_single_tab_bar()）；摘要与平铺 Section 表单在前，附属 FlyTable 预览在后。",
        data_boundary: "可执行动作必须绑定 procedure 或显式实现 run_action()；维度切换与保存后同步重载预览数据。",
        usability_criteria: "切维度时保护未保存修改；保存后重新读取预览并确认另一端真实生效；390px 窄屏单列无溢出。",
        gaps_and_questions: "确认哪些筛选参数允许进 URL 分享、维度切换时哪些局部状态重置，以及预览口径。",
        source_layout: "按模块建 admin/<页面>/mod.rs（可拆 form.rs / preview.rs / tests.rs）。",
    },
    PlanTemplate {
        kind: "dashboard",
        title: "仪表盘与指标总览",
        primary_entry: "DashboardContract 与统计/图表/TableWidget 卡片",
        switch_when: "主任务是逐条查找并处理记录时回到 ResourceContract 列表；混合表单与专用操作换 PageContract。",
        default_position: "挂在 Panel 首页或专题总览入口，核心指标、待办与常用入口优先。",
        state_and_order: "每卡只表达一个主题；宽屏可设 columns(Some(3))，平板两列、手机单列；趋势用时序图，对比用柱状图。",
        data_boundary: "指标标明业务日、时区、单位、分母与更新时间；不从分页列表求总额，禁止填入模拟数据。",
        usability_criteria: "单卡失败仅卡内重试不影响其他卡；区分过期、无数据与真实 0 值；钻取明细携带实际筛选条件。",
        gaps_and_questions: "确认统计时区、缓存刷新周期、并发预算与无权卡片的降级表现。",
        source_layout: "按主题建 admin/dashboard/<主题>.rs，卡片状态映射与权限测试放 tests.rs。",
    },
];

pub(super) fn plan(args: &ParsedArgs) -> Result<Output, AppErr> {
    let kind_raw: Option<String> = args
        .value("kind")
        .map_err(|error| usage_error(error.to_string()))?;
    let kind = kind_raw.as_deref().unwrap_or("resource");
    let Some(tpl) = TEMPLATES
        .iter()
        .find(|item| item.kind.eq_ignore_ascii_case(kind))
    else {
        let valid: Vec<&str> = TEMPLATES.iter().map(|item| item.kind).collect();
        return Err(usage_error(format!(
            "unknown --kind {kind:?}; valid kinds: {}",
            valid.join(", ")
        )));
    };

    let goal: Option<String> = args
        .value("goal")
        .map_err(|error| usage_error(error.to_string()))?;
    let resource: Option<String> = args
        .value("resource")
        .map_err(|error| usage_error(error.to_string()))?;

    let goal_text = goal
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("（待填：谁在什么对象上，看到什么后，要做哪一个决定）");
    let position_text = match resource.as_deref().filter(|value| !value.trim().is_empty()) {
        Some(name) => format!("{name} · {}", tpl.default_position),
        None => tpl.default_position.to_owned(),
    };

    let version = version_source();
    let enabled = enabled_livecell_features();
    let ux_principles = [
        "即时生效：减少无意义的二次跳转与人工同步步骤",
        "系统自做：写操作优先 audit_entity() 自动审计，无注册项自动隐藏导航",
        "按可逆性与影响面定摩擦：高危保存用 FormConfirm，批量/高危用 with_preview()，开关与动作确认保持单一事实源",
        "统一心智模型：页头、表单、表格、详情与自定义页沿用同一视觉与交互约定",
    ];

    if args.has_flag(JSON_OPTION) {
        return Ok(Output::Value(json!({
            "version": version,
            "enabled_livecell_features": enabled,
            "kind": tpl.kind,
            "title": tpl.title,
            "primary_entry": tpl.primary_entry,
            "switch_when": tpl.switch_when,
            "source_layout": tpl.source_layout,
            "ux_principles": ux_principles,
            "plan": {
                "role_and_outcome": goal_text,
                "existing_position": position_text,
                "order_and_state": tpl.state_and_order,
                "data_boundary": tpl.data_boundary,
                "usability_criteria": tpl.usability_criteria,
                "gaps_and_open_questions": tpl.gaps_and_questions,
            }
        })));
    }

    let mut out = String::new();
    out.push_str(&format!("# Fly 页面计划 · {}\n\n", tpl.title));
    out.push_str(&format!(
        "- **版本来源**：`kxed {}`（`{}`）· {}\n",
        KXED_VERSION,
        kxed_revision(),
        version_status_text()
    ));
    out.push_str(&format!("- **推荐入口**：{}\n", tpl.primary_entry));
    out.push_str(&format!("- **何时换入口**：{}\n", tpl.switch_when));
    out.push_str(&format!("- **建议文件位置**：{}\n\n", tpl.source_layout));
    out.push_str("| 要说明的事 | 计划内容 |\n| --- | --- |\n");
    out.push_str(&format!("| 角色与结果 | {goal_text} |\n"));
    out.push_str(&format!("| 现有位置 | {position_text} |\n"));
    out.push_str(&format!("| 先后与状态 | {} |\n", tpl.state_and_order));
    out.push_str(&format!("| 数据边界 | {} |\n", tpl.data_boundary));
    out.push_str(&format!("| 可用性判定 | {} |\n", tpl.usability_criteria));
    out.push_str(&format!(
        "| 差距与待确认 | {} |\n\n",
        tpl.gaps_and_questions
    ));
    out.push_str("## 四条简洁交互原则核对\n\n");
    for item in ux_principles {
        out.push_str(&format!("- {item}\n"));
    }
    out.push_str("\n同版细节检索：`cargo run -- ai docs show --query <主题或类型>`\n");
    Ok(Output::text(out.trim_end()))
}
