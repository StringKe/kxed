//! 导入：通过可插拔 [`ImportFormat`] 按上限解析文件，列名对上表单顶层字段后逐行校验并经 `create` 独立写入。
//! 失败的行记录原始数据与原因，结果页支持按已注册格式一键下载失败行回执，其余合法行照常写入。

use super::document::{self, Exit};
use super::format::TransferFormats;
use super::import_fields::{ImportField, fields, fields_from_schema, set_import_path};
use super::receipt;
use super::sheet::{MAX_IMPORT_ROWS, Sheet, SheetError, SheetRow};
use super::{Head, TransferFailure, TransferRequest};
use crate::fly::i18n;
use crate::fly::panel::PanelFrame;
use crate::fly::resource::{FormScope, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::schema::dehydrate::get_path;
use crate::sdui::schema::derived::covers;
use crate::sdui::{Language, MessageArg, RenderOperation, Schema};
use serde_json::{Map, Value};

/// 一行的失败：行号是这一行在文件里的起始行，文案按请求语言，同时保留原始单元格供回执导出。
pub(super) struct Failure {
    pub line: u64,
    pub message: String,
    pub cells: Vec<String>,
}

#[derive(Default)]
pub(super) struct Report {
    pub created: usize,
    pub headers: Vec<String>,
    pub failures: Vec<Failure>,
    pub stopped: Option<u64>,
    pub ignored: Vec<String>,
}

/// 导入的一次出页：绑定后的地址、请求事实与 Panel 外壳（挂在 Panel 里时才有）。
pub(super) struct Page<'a> {
    pub routes: &'a ResourceRoutes,
    pub request: &'a TransferRequest,
    pub frame: Option<&'a PanelFrame>,
    pub head: &'a Head,
    pub formats: &'a TransferFormats,
}

pub(super) fn form<R: ResourceContract>(resource: &R, page: &Page<'_>) -> String {
    let (routes, request) = (page.routes, page.request);
    let language = &request.language;
    let fields = fields(resource, request)
        .into_iter()
        .map(|field| field.name)
        .collect::<Vec<_>>()
        .join(", ");
    let note = i18n::text(
        language,
        "fly-import-help",
        &[
            ("fields", MessageArg::from(fields)),
            ("rows", count(MAX_IMPORT_ROWS)),
        ],
    );
    let (action, cancel) = (routes.import(), routes.index());
    let accept = page.formats.accept_attribute();
    let templates: Vec<Exit> = page
        .formats
        .export_formats()
        .iter()
        .map(|format| Exit {
            label: format!("Download {} template", format.label()),
            href: format!("{}?format={}", routes.import_template(), format.id()),
        })
        .collect();
    let form = document::upload_form(
        language,
        &request.csrf,
        &action,
        &note,
        &cancel,
        &accept,
        &templates,
    );
    document::page(
        language,
        &heading::<R>(language),
        page.frame,
        page.head,
        vec![form],
    )
}

pub(super) async fn run<R: ResourceContract>(
    resource: &R,
    page: &Page<'_>,
    filename: Option<&str>,
    bytes: &[u8],
) -> Result<String, TransferFailure> {
    let request = page.request;
    let language = &request.language;
    let rejected = |key: &str, args: &[(&str, MessageArg)]| Err(rejection(page, key, args));
    let Some(format) = page.formats.find_import(filename, bytes) else {
        return Err(custom_rejection(
            page,
            "Unsupported file format for import".to_owned(),
        ));
    };
    let sheet = match format.parse(bytes) {
        Ok(sheet) => sheet,
        Err(SheetError::Invalid(message)) => return Err(custom_rejection(page, message)),
        Err(error) => {
            let (key, args) = sheet_error(&error);
            return rejected(key, &args);
        }
    };
    let form = resource.form_for(FormScope::Import);
    let import_fields = fields_from_schema(resource, &form, request);
    let labels: Vec<(String, &str)> = import_fields
        .iter()
        .map(|field| (normalize_col(&field.label), field.name.as_str()))
        .collect();
    let mapped: Vec<Option<String>> = sheet
        .header
        .iter()
        .map(|name| {
            let cleaned = normalize_col(name);
            import_fields
                .iter()
                .find(|field| field.name == *name || normalize_col(&field.name) == cleaned)
                .map(|field| field.name.clone())
                .or_else(|| {
                    labels
                        .iter()
                        .find(|(label, _)| *label == cleaned)
                        .map(|(_, field)| (*field).to_owned())
                })
        })
        .collect();
    if mapped.iter().all(Option::is_none) {
        let names = MessageArg::from(
            import_fields
                .iter()
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
        return rejected("fly-import-no-columns", &[("fields", names)]);
    }
    let mut seen_fields: Vec<(&str, &str)> = Vec::new();
    for (header, field) in sheet.header.iter().zip(&mapped) {
        let Some(field) = field.as_deref() else {
            continue;
        };
        for &(prev_header, prev_field) in &seen_fields {
            if prev_field == field {
                return rejected(
                    "fly-import-duplicate-column",
                    &[("column", MessageArg::from(header.clone()))],
                );
            }
            if covers(prev_field, field) || covers(field, prev_field) {
                return Err(custom_rejection(
                    page,
                    format!(
                        "columns `{prev_header}` and `{header}` conflict on path `{prev_field}` / `{field}`"
                    ),
                ));
            }
        }
        seen_fields.push((header.as_str(), field));
    }
    let mut report = Report {
        headers: sheet.header.clone(),
        ignored: unmapped(&sheet, &mapped),
        ..Report::default()
    };
    for row in &sheet.rows {
        match create_row(resource, request, &sheet, &mapped, row).await {
            Ok(()) => report.created += 1,
            Err(error) if error.is_retryable() => {
                report.stopped = Some(row.line);
                report
                    .failures
                    .push(failure(row, &error, &import_fields, &form, language));
                break;
            }
            Err(error) => {
                report
                    .failures
                    .push(failure(row, &error, &import_fields, &form, language))
            }
        }
    }
    Ok(receipt::outcome::<R>(&report, page))
}

fn normalize_col(raw: &str) -> String {
    raw.trim().trim_end_matches('*').trim().to_ascii_lowercase()
}

/// 状态码保持 413：host 准入层与 SecurityPlugin 只保留 handler 自己给出的 413，其余状态在请求体超限时换成裸 413。
pub(super) fn too_large(page: &Page<'_>) -> TransferFailure {
    let mut failure = rejection(page, "fly-import-upload-too-large", &[]);
    failure.status = 413;
    failure
}

fn rejection(page: &Page<'_>, key: &str, args: &[(&str, MessageArg)]) -> TransferFailure {
    let language = &page.request.language;
    custom_rejection(page, i18n::text(language, key, args))
}

fn custom_rejection(page: &Page<'_>, message: String) -> TransferFailure {
    let language = &page.request.language;
    let error = ResourceError::invalid(message);
    let again = Exit {
        label: i18n::text(language, "fly-import-again", &[]),
        href: page.routes.import(),
    };
    document::failure(language, &error, Some(again), page.frame, page.head)
}

fn unmapped(sheet: &Sheet, mapped: &[Option<String>]) -> Vec<String> {
    sheet
        .header
        .iter()
        .zip(mapped)
        .filter(|(_, field)| field.is_none())
        .map(|(name, _)| name.clone())
        .collect()
}

/// 单元格按文本写入导入路径后交给 `FormScope::Import` 校验与提交面转换，拒绝路径冲突或被静默丢弃的非空列。
async fn create_row<R: ResourceContract>(
    resource: &R,
    request: &TransferRequest,
    sheet: &Sheet,
    mapped: &[Option<String>],
    row: &SheetRow,
) -> Result<(), ResourceError> {
    if row.cells.len() != sheet.header.len() {
        let message = i18n::text(&request.language, "fly-import-row-width", &[]);
        return Err(ResourceError::invalid(message));
    }
    let viewer = &request.viewer;
    let mut data = match resource.blank_form_for(viewer) {
        value @ Value::Object(_) => value,
        _ => Value::Object(Map::new()),
    };
    for (field, cell) in mapped.iter().zip(&row.cells) {
        if let Some(field) = field {
            set_import_path(&mut data, field, Value::String(cell.clone()))
                .map_err(ResourceError::invalid)?;
        }
    }
    let validator = resource.validator_for(FormScope::Import);
    ResourceError::validate_localized(&validator, &data, viewer, &request.language)?;
    let submitted =
        resource
            .dehydrator_for(FormScope::Import)
            .apply_as(&data, viewer, RenderOperation::Event);
    for (field, cell) in mapped.iter().zip(&row.cells) {
        if let Some(field) = field
            && !cell.is_empty()
            && get_path(&submitted, field).is_none()
        {
            return Err(ResourceError::invalid(format!(
                "column `{field}` cannot be represented in submitted record"
            )));
        }
    }
    let id = resource.create(viewer, &submitted).await?;
    crate::fly::resource::audit::record_mutation::<R>(
        viewer,
        "create",
        [id.to_string()],
        &submitted,
    )
    .await;
    Ok(())
}

/// 字段错误写成「称呼：文案」，每个字段只取第一条：`required` 在前、其余按声明顺序，后面的规则多半是同一处输入的连带结果。
fn failure(
    row: &SheetRow,
    error: &ResourceError,
    import_fields: &[ImportField],
    form: &Schema,
    language: &Language,
) -> Failure {
    let message = match error.field_errors().is_empty() {
        true => error.localized_message(language),
        false => error
            .field_errors()
            .iter()
            .filter_map(|(field, messages)| {
                let label = import_fields
                    .iter()
                    .find(|entry| entry.name == *field)
                    .map(|entry| entry.label.clone())
                    .or_else(|| form.field_label(field, language))
                    .unwrap_or_else(|| field.clone());
                let args = [
                    ("field", MessageArg::from(label)),
                    ("message", MessageArg::from(messages.first()?.clone())),
                ];
                Some(i18n::text(language, "fly-import-field-error", &args))
            })
            .collect::<Vec<_>>()
            .join(" / "),
    };
    Failure {
        line: row.line,
        message,
        cells: row.cells.clone(),
    }
}

pub(super) fn heading<R: ResourceContract>(language: &Language) -> String {
    let resource = MessageArg::from(R::localized_plural_label(language));
    i18n::text(language, "fly-import-heading", &[("resource", resource)])
}

pub(super) fn count(value: impl TryInto<i64>) -> MessageArg {
    MessageArg::from(value.try_into().unwrap_or(i64::MAX))
}

/// 行号是编号不是数量，按文本传，Fluent 不按语言加千分位。
pub(super) fn line(value: u64) -> MessageArg {
    MessageArg::from(value.to_string())
}

fn sheet_error(error: &SheetError) -> (&'static str, Vec<(&'static str, MessageArg)>) {
    match error {
        SheetError::TooLarge => ("fly-import-too-large", Vec::new()),
        SheetError::TooManyRows => (
            "fly-import-too-many-rows",
            vec![("rows", count(MAX_IMPORT_ROWS))],
        ),
        SheetError::NoHeader => ("fly-import-no-header", Vec::new()),
        SheetError::BlankColumn => ("fly-import-blank-column", Vec::new()),
        SheetError::DuplicateColumn(name) => (
            "fly-import-duplicate-column",
            vec![("column", MessageArg::from(name.clone()))],
        ),
        SheetError::Encoding(at) => ("fly-import-encoding", vec![("line", line(*at))]),
        SheetError::Malformed(at) => ("fly-import-malformed", vec![("line", line(*at))]),
        SheetError::Invalid(_) => ("fly-import-malformed", vec![("line", line(1))]),
    }
}
