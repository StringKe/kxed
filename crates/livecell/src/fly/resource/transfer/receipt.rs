//! Fly 导入模板下载、失败行错误回执生成与结果页渲染。

use super::TransferRequest;
use super::document::{self, Exit, bullet_list};
use super::export::query_param;
use super::format::{ImportErrorRow, TemplateColumn, TransferDownload, TransferFormats};
use super::import::{Page, Report, count, heading, line};
use super::import_fields::fields as import_fields;
use super::sheet::MAX_IMPORT_BYTES;
use crate::fly::i18n;
use crate::fly::resource::{ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes};
use crate::sdui::{MessageArg, ResultStatus};
use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};

/// 导入结果页携带的失败行回执序列化载体。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ReceiptPayload {
    pub headers: Vec<String>,
    pub rows: Vec<ImportErrorRow>,
}

pub(super) fn encode_payload(headers: &[String], rows: &[ImportErrorRow]) -> Option<String> {
    let payload = ReceiptPayload {
        headers: headers.to_vec(),
        rows: rows.to_vec(),
    };
    let encoded = serde_json::to_string(&payload).ok()?;
    (encoded.len() <= MAX_IMPORT_BYTES).then_some(encoded)
}

pub(super) fn outcome<R: ResourceContract>(report: &Report, page: &Page<'_>) -> String {
    let (routes, language) = (page.routes, &page.request.language);
    let t = |key: &str, args: &[(&str, MessageArg)]| i18n::text(language, key, args);
    let resource = MessageArg::from(R::localized_label(language));
    let created = t(
        "fly-import-created",
        &[("count", count(report.created)), ("resource", resource)],
    );
    let status = match (report.created, report.failures.len()) {
        (_, 0) => ResultStatus::Success,
        (0, _) => ResultStatus::Error,
        _ => ResultStatus::Warning,
    };
    let detail = (!report.failures.is_empty()).then(|| {
        t(
            "fly-import-failed-rows",
            &[("count", count(report.failures.len()))],
        )
    });
    let exits = [
        Exit {
            label: t(
                "fly-back-to",
                &[(
                    "resource",
                    MessageArg::from(R::localized_plural_label(language)),
                )],
            ),
            href: routes.index(),
        },
        Exit {
            label: t("fly-import-again", &[]),
            href: routes.import(),
        },
    ];
    let mut blocks = vec![document::result(status, created, detail, &exits)];
    if !report.failures.is_empty() {
        let error_rows: Vec<ImportErrorRow> = report
            .failures
            .iter()
            .map(|item| ImportErrorRow {
                line: item.line,
                reason: item.message.clone(),
                cells: item.cells.clone(),
            })
            .collect();
        if let Some(payload) = encode_payload(&report.headers, &error_rows) {
            let format_buttons: Vec<(&'static str, String)> = page
                .formats
                .export_formats()
                .iter()
                .map(|format| {
                    (
                        format.id(),
                        t(
                            "fly-import-download-failed",
                            &[("format", MessageArg::from(format.label()))],
                        ),
                    )
                })
                .collect();
            blocks.push(document::error_receipt_form(
                &page.request.csrf,
                &routes.import_errors(),
                &payload,
                &format_buttons,
            ));
        }
    }
    let mut notes: Vec<String> = report
        .failures
        .iter()
        .map(|failure| {
            t(
                "fly-import-row-failed",
                &[
                    ("line", line(failure.line)),
                    ("message", MessageArg::from(failure.message.clone())),
                ],
            )
        })
        .collect();
    if let Some(at) = report.stopped {
        notes.push(t("fly-import-stopped", &[("line", line(at))]));
    }
    if !report.restricted_columns.is_empty() {
        notes.push(format!(
            "These columns are restricted and their uploaded values were not adopted: {}",
            report.restricted_columns.join(", ")
        ));
    }
    if !report.unsupported_columns.is_empty() {
        notes.push(format!(
            "These columns use unsupported paths and were ignored: {}",
            report.unsupported_columns.join(", ")
        ));
    }
    if !report.ignored.is_empty() {
        let columns = MessageArg::from(report.ignored.join(", "));
        notes.push(t("fly-import-ignored-columns", &[("columns", columns)]));
    }
    for entry in &report.row_restricted {
        notes.push(format!(
            "Row {}: uploaded values for restricted columns were not adopted: {}",
            entry.line,
            entry.columns.join(", ")
        ));
    }
    if !notes.is_empty() {
        blocks.push(bullet_list(notes));
    }
    document::page(
        language,
        &heading::<R>(language),
        page.frame,
        page.head,
        blocks,
    )
}

pub(super) fn template<R: ResourceContract>(
    resource: &R,
    routes: &ResourceRoutes,
    request: &TransferRequest,
    formats: &TransferFormats,
) -> Result<TransferDownload, ResourceError> {
    let format_id = query_param(request.query.as_deref(), "format").unwrap_or("csv");
    let format = formats.find_export(format_id).ok_or_else(|| {
        ResourceError::invalid(format!("unsupported template format `{format_id}`"))
    })?;
    let columns: Vec<TemplateColumn> = import_fields(resource, request)
        .into_iter()
        .map(|field| TemplateColumn {
            name: field.name,
            label: field.label,
            required: field.required,
        })
        .collect();
    let bytes = format
        .render_template(&routes.key(), &columns)
        .map_err(|error| ResourceError::new(ResourceErrorKind::Failed, error))?;
    Ok(TransferDownload {
        filename: format!("{}-template.{}", routes.key(), format.extension()),
        content_type: format.content_type().to_owned(),
        body: stream::once(async move { Ok(bytes) }).boxed(),
    })
}

pub(super) fn error_receipt(
    routes: &ResourceRoutes,
    format_id: &str,
    raw_payload: &str,
    formats: &TransferFormats,
) -> Result<TransferDownload, ResourceError> {
    if raw_payload.len() > MAX_IMPORT_BYTES {
        return Err(ResourceError::invalid("receipt payload is too large"));
    }
    let format = formats.find_export(format_id).ok_or_else(|| {
        ResourceError::invalid(format!("unsupported receipt format `{format_id}`"))
    })?;
    let payload: ReceiptPayload = serde_json::from_str(raw_payload)
        .map_err(|_| ResourceError::invalid("invalid error receipt payload"))?;
    let bytes = format
        .render_error_receipt(&routes.key(), &payload.headers, &payload.rows)
        .map_err(|error| ResourceError::new(ResourceErrorKind::Failed, error))?;
    Ok(TransferDownload {
        filename: format!("{}-errors.{}", routes.key(), format.extension()),
        content_type: format.content_type().to_owned(),
        body: stream::once(async move { Ok(bytes) }).boxed(),
    })
}
