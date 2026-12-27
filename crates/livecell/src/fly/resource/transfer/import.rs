//! 导入：通过可插拔 [`ImportFormat`] 按上限解析文件，列名对上表单顶层字段后逐行校验并经 `create` 独立写入。
//! 失败的行记录原始数据与原因，结果页支持按已注册格式一键下载失败行回执，其余合法行照常写入。

use super::document::{self, Exit};
use super::format::TransferFormats;
use super::import_fields::{
    ColumnTarget, FieldStatus, ImportField, all_fields_from_schema, fields, map_headers,
    prepare_row_data,
};
use super::receipt;
use super::sheet::{MAX_IMPORT_ROWS, Sheet, SheetError, SheetRow};
use super::{Head, TransferFailure, TransferRequest};
use crate::fly::i18n;
use crate::fly::panel::PanelFrame;
use crate::fly::resource::{FormScope, ResourceContract, ResourceError, ResourceRoutes};
use crate::sdui::schema::derived::covers;
use crate::sdui::{Language, MessageArg, RenderOperation, Schema};
use serde_json::{Map, Value};

/// 一行的失败：行号是这一行在文件里的起始行，文案按请求语言，同时保留原始单元格供回执导出。
pub(super) struct Failure {
    pub line: u64,
    pub message: String,
    pub cells: Vec<String>,
}

/// 某一行里因当前行条件受限而未采用的上传列。
pub(super) struct RowRestricted {
    pub line: u64,
    pub columns: Vec<String>,
}

#[derive(Default)]
pub(super) struct Report {
    pub created: usize,
    pub headers: Vec<String>,
    pub failures: Vec<Failure>,
    pub stopped: Option<u64>,
    pub ignored: Vec<String>,
    pub restricted_columns: Vec<String>,
    pub unsupported_columns: Vec<String>,
    pub row_restricted: Vec<RowRestricted>,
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
    let declared_fields = all_fields_from_schema(resource, &form, request);
    let mapped = map_headers(&sheet.header, &declared_fields)
        .map_err(|message| custom_rejection(page, message))?;
    if !mapped
        .iter()
        .any(|target| matches!(target, ColumnTarget::Importable(_)))
    {
        let names = MessageArg::from(
            declared_fields
                .iter()
                .filter(|field| field.status == FieldStatus::Importable)
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
        return rejected("fly-import-no-columns", &[("fields", names)]);
    }
    let mut seen_fields: Vec<(&str, &str)> = Vec::new();
    for (header, target) in sheet.header.iter().zip(&mapped) {
        let ColumnTarget::Importable(field) = target else {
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
        seen_fields.push((header.as_str(), field.as_str()));
    }
    let mut report = Report {
        headers: sheet.header.clone(),
        ignored: columns_matching(&sheet, &mapped, |t| matches!(t, ColumnTarget::Unknown)),
        restricted_columns: columns_matching(&sheet, &mapped, |t| {
            matches!(t, ColumnTarget::Restricted)
        }),
        unsupported_columns: columns_matching(&sheet, &mapped, |t| {
            matches!(t, ColumnTarget::UnsupportedPath)
        }),
        ..Report::default()
    };
    for row in &sheet.rows {
        match create_row(resource, &form, request, &sheet, &mapped, row).await {
            Ok(skipped) => {
                report.created += 1;
                if !skipped.is_empty() {
                    report.row_restricted.push(RowRestricted {
                        line: row.line,
                        columns: skipped,
                    });
                }
            }
            Err(error) if error.is_retryable() => {
                report.stopped = Some(row.line);
                report
                    .failures
                    .push(failure(row, &error, &declared_fields, &form, language));
                break;
            }
            Err(error) => {
                report
                    .failures
                    .push(failure(row, &error, &declared_fields, &form, language))
            }
        }
    }
    Ok(receipt::outcome::<R>(&report, page))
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

fn columns_matching(
    sheet: &Sheet,
    mapped: &[ColumnTarget],
    predicate: impl Fn(&ColumnTarget) -> bool,
) -> Vec<String> {
    sheet
        .header
        .iter()
        .zip(mapped)
        .filter(|(_, target)| predicate(target))
        .map(|(name, _)| name.clone())
        .collect()
}

/// 单元格按当前实际行的可写性写入导入路径后交给 `FormScope::Import` 校验与提交面转换；受限列不采纳上传值并保留服务端默认值。
async fn create_row<R: ResourceContract>(
    resource: &R,
    form: &Schema,
    request: &TransferRequest,
    sheet: &Sheet,
    mapped: &[ColumnTarget],
    row: &SheetRow,
) -> Result<Vec<String>, ResourceError> {
    if row.cells.len() != sheet.header.len() {
        let message = i18n::text(&request.language, "fly-import-row-width", &[]);
        return Err(ResourceError::invalid(message));
    }
    let viewer = &request.viewer;
    let base = match resource.blank_form_for(viewer) {
        value @ Value::Object(_) => value,
        _ => Value::Object(Map::new()),
    };
    let (data, restricted) =
        prepare_row_data(form, request, &base, &sheet.header, mapped, &row.cells)
            .map_err(ResourceError::invalid)?;
    let validator = resource.validator_for(FormScope::Import);
    ResourceError::validate_localized(&validator, &data, viewer, &request.language)?;
    let submitted =
        resource
            .dehydrator_for(FormScope::Import)
            .apply_as(&data, viewer, RenderOperation::Event);
    let id = resource.create(viewer, &submitted).await?;
    crate::fly::resource::audit::record_mutation::<R>(
        viewer,
        "create",
        [id.to_string()],
        &submitted,
    )
    .await;
    Ok(restricted)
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
