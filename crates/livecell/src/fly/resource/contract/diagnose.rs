//! 详情页字段投影诊断：检测 `detail()` 渲染引用的条目是否在投影中被漏声明丢弃，
//! 区分现存值、业务空值、漏声明丢弃与原始记录缺失，只输出结构与原因，绝不泄露真实值。

use super::ResourceContract;
use crate::sdui::infolist::collect_rendered_entry_names;
use crate::sdui::schema::dehydrate::get_path;
use crate::sdui::ClosureCtx;
use serde_json::Value;
use std::fmt::Write;

/// 单个详情字段在投影后的状态分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailFieldStatus {
    /// 投影结果中存在非空值。
    Present,
    /// 投影结果中存在该键，但值为业务 `null`。
    NullValue,
    /// 原始记录中存在该键，但未在 `form()` / `infolist()` / `detail_fields()` 声明而被投影丢弃。
    UndeclaredDropped,
    /// 原始记录与投影结果均不存在该键。
    MissingInRecord,
}

/// 单个详情条目的诊断结论（不含真实业务值）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailFieldDiagnostic {
    pub name: String,
    pub status: DetailFieldStatus,
    /// 该字段在原始记录中为布尔类型且被投影丢弃，若详情展示函数对缺键回退 `false` 将产出错误业务结论。
    pub bool_fallback_risk: bool,
}

/// 一次详情页投影诊断报告。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailProjectionReport {
    pub resource: String,
    pub fields: Vec<DetailFieldDiagnostic>,
}

impl DetailProjectionReport {
    /// 是否存在被投影丢弃的未声明字段。
    pub fn has_missing_declarations(&self) -> bool {
        self.fields
            .iter()
            .any(|field| field.status == DetailFieldStatus::UndeclaredDropped)
    }

    /// 返回所有被投影丢弃的未声明字段路径。
    pub fn undeclared_fields(&self) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|field| field.status == DetailFieldStatus::UndeclaredDropped)
            .map(|field| field.name.as_str())
            .collect()
    }

    /// 返回存在布尔缺值回退风险的字段路径。
    pub fn bool_fallback_fields(&self) -> Vec<&str> {
        self.fields
            .iter()
            .filter(|field| field.bool_fallback_risk)
            .map(|field| field.name.as_str())
            .collect()
    }

    /// 输出不含任何真实值的紧凑诊断摘要，供开发日志与测试断言使用。
    pub fn summary(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "resource: {}", self.resource);
        for field in &self.fields {
            let status = match field.status {
                DetailFieldStatus::Present => "present",
                DetailFieldStatus::NullValue => "null",
                DetailFieldStatus::UndeclaredDropped => "undeclared_dropped",
                DetailFieldStatus::MissingInRecord => "missing_in_record",
            };
            if field.bool_fallback_risk {
                let _ = writeln!(out, "- {}: {status} (bool_fallback_risk)", field.name);
            } else {
                let _ = writeln!(out, "- {}: {status}", field.name);
            }
        }
        out
    }
}

/// 诊断默认 `record_value` 对 `detail()` 的字段覆盖情况；不输出任何真实字段值。
pub fn diagnose_detail_projection<R: ResourceContract + ?Sized>(
    record: &R::Record,
) -> DetailProjectionReport {
    let raw = serde_json::to_value(record).unwrap_or(Value::Null);
    let projected = R::record_value(record);
    diagnose_detail_value::<R>(&raw, &projected)
}

/// 给定原始记录 JSON 与实际投影 JSON（如 `view_record_value` 输出），诊断 `detail()` 引用字段的去向；不输出任何真实值。
pub fn diagnose_detail_value<R: ResourceContract + ?Sized>(
    raw: &Value,
    projected: &Value,
) -> DetailProjectionReport {
    let entry_names = collect_rendered_entry_names(|| {
        let _ = R::detail(projected).render_to_string(&ClosureCtx::empty());
    });
    let fields = entry_names
        .into_iter()
        .map(|name| {
            let projected_val = get_path(projected, &name);
            let raw_val = get_path(raw, &name);
            let (status, bool_fallback_risk) = match (projected_val, raw_val) {
                (Some(Value::Null), _) => (DetailFieldStatus::NullValue, false),
                (Some(_), _) => (DetailFieldStatus::Present, false),
                (None, Some(raw_v)) => (
                    DetailFieldStatus::UndeclaredDropped,
                    matches!(raw_v, Value::Bool(_)),
                ),
                (None, None) => (DetailFieldStatus::MissingInRecord, false),
            };
            DetailFieldDiagnostic {
                name,
                status,
                bool_fallback_risk,
            }
        })
        .collect();
    DetailProjectionReport {
        resource: R::label(),
        fields,
    }
}
