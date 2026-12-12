//! 导出与导入的合同：无权拒绝、行数与字节上限、逐行校验失败带文件行号、按当前筛选导出可见列且只写放行 `View` 的行。

use super::support::Notes;
use crate::fly::resource::transfer::sheet::MAX_IMPORT_BYTES;
use crate::fly::resource::transfer::{PanelGate, ResourceTransfer, TransferRequest, TransferRoute};
use crate::fly::{ResourceAccess, ResourceContract, ResourceOperation};
use crate::sdui::{Language, Viewer};
use futures_util::StreamExt;
use std::collections::BTreeMap;
use std::sync::Arc;

fn transfer(notes: &Notes, panel_allows: bool) -> TransferRoute {
    let notes = notes.clone();
    let gate: PanelGate = Arc::new(move |_, _, _| Box::pin(async move { Ok(panel_allows) }));
    let handler = ResourceTransfer::new(Arc::new(move || notes.clone()), Notes::routes(), gate);
    TransferRoute::new("/notes".to_owned(), true, true, Arc::new(handler))
}

fn request(query: Option<&str>) -> TransferRequest {
    TransferRequest {
        viewer: Viewer::anonymous(),
        params: BTreeMap::new(),
        query: query.map(str::to_owned),
        language: Language::default(),
        csrf: "token".to_owned(),
    }
}

fn allowed(rows: u64) -> Notes {
    let notes = Notes::with_rows(rows);
    notes.allow_action("export", None, true);
    notes.allow_action("import", None, true);
    notes
}

async fn exported(notes: &Notes, query: Option<&str>) -> String {
    let download = match transfer(notes, true).export(request(query)).await {
        Ok(download) => download,
        Err(failure) => panic!(
            "export failed with {}: {}",
            failure.status, failure.document
        ),
    };
    assert_eq!(download.filename, "notes.csv");
    let chunks: Vec<Vec<u8>> = download
        .body
        .map(|chunk| chunk.expect("chunk"))
        .collect()
        .await;
    String::from_utf8(chunks.concat()).unwrap()
}

#[tokio::test]
async fn export_and_import_are_denied_without_the_action_grant_or_panel_access() {
    let notes = Notes::with_rows(2);
    for failure in [
        transfer(&notes, true).export(request(None)).await.err(),
        transfer(&notes, true)
            .import_page(request(None))
            .await
            .err(),
        transfer(&allowed(2), false)
            .export(request(None))
            .await
            .err(),
    ] {
        assert_eq!(failure.expect("denied").status, 403);
    }
    let reader = allowed(2);
    reader.set_access(ResourceAccess::none().allow(ResourceOperation::List));
    let imported = transfer(&reader, true)
        .import(request(None), b"title\nNew".to_vec())
        .await;
    assert_eq!(imported.expect_err("no create grant").status, 403);
    assert_eq!(reader.titles().len(), 2, "nothing was written");
}

#[tokio::test]
async fn export_writes_the_filtered_rows_the_viewer_may_view() {
    let notes = allowed(3);
    notes.set_record_access(2, ResourceAccess::none().allow(ResourceOperation::List));
    let text = exported(&notes, None).await;
    assert_eq!(text, "\u{feff}Title\nNote 1\nNote 3\n");
    let text = exported(&notes, Some("notes_s_title=3")).await;
    assert_eq!(text, "\u{feff}Title\nNote 3\n");
}

#[tokio::test]
async fn export_refuses_more_than_ten_thousand_rows_before_sending_anything() {
    let failure = transfer(&allowed(10_001), true)
        .export(request(None))
        .await
        .err();
    assert_eq!(failure.expect("over the limit").status, 422);
}

#[tokio::test]
async fn import_reports_each_failed_row_by_its_line_and_keeps_the_others() {
    let notes = allowed(0);
    let csv = "title,extra\nFirst,x\n,x\n\"Two\nlines\",x\nshort\n";
    let page = transfer(&notes, true)
        .import(request(None), csv.as_bytes().to_vec())
        .await;
    let page = page.unwrap_or_else(|failure| panic!("{}", failure.document));
    let page = crate::fly::strip_kx_anchors(&page);
    assert_eq!(notes.titles(), ["First", "Two\nlines"]);
    assert!(page.contains("2 records imported"), "{page}");
    assert!(page.contains("2 rows were not imported"), "{page}");
    assert!(page.contains("Row 3: Title: "), "{page}");
    assert!(
        page.contains("Row 6: This row has a different number"),
        "{page}"
    );
    assert!(page.contains("ignored: extra"), "{page}");
}

#[tokio::test]
async fn import_rejects_oversized_files_before_writing_any_row() {
    let notes = allowed(0);
    let mut rows = String::from("title\n");
    for index in 0..1001 {
        rows.push_str(&format!("Row {index}\n"));
    }
    let too_many = transfer(&notes, true)
        .import(request(None), rows.into_bytes())
        .await;
    let failure = too_many.expect_err("too many rows");
    assert_eq!(failure.status, 422);
    assert!(
        failure.document.contains("more than 1,000 rows"),
        "{}",
        failure.document
    );
    let too_large = vec![b'a'; MAX_IMPORT_BYTES + 1];
    let failure = transfer(&notes, true)
        .import(request(None), too_large)
        .await
        .err();
    assert_eq!(failure.expect("too large").status, 422);
    let unknown = transfer(&notes, true)
        .import(request(None), b"name\nx".to_vec())
        .await;
    assert_eq!(unknown.expect_err("no mapped column").status, 422);
    assert!(notes.titles().is_empty());
}

/// host 读文件时请求体超过上限：413 结果页说明超过服务器上限并给出再导入的出口；拒绝仍按准入与权限给结论。
#[tokio::test]
async fn an_import_cut_off_by_the_request_body_limit_is_a_413_result_page() {
    let failure = transfer(&allowed(0), true)
        .import_too_large(request(None))
        .await;
    assert_eq!(failure.status, 413);
    assert!(
        failure
            .document
            .contains("The upload is larger than the server accepts"),
        "{}",
        failure.document
    );
    assert!(
        failure.document.contains("href=\"/notes/import\""),
        "{}",
        failure.document
    );
    let denied = transfer(&allowed(0), false)
        .import_too_large(request(None))
        .await;
    assert_eq!(denied.status, 403);
}

#[tokio::test]
async fn the_import_page_carries_the_session_token_and_names_the_fields() {
    let page = transfer(&allowed(0), true).import_page(request(None)).await;
    let page = page.unwrap_or_else(|failure| panic!("{}", failure.document));
    let page = crate::fly::strip_kx_anchors(&page);
    assert!(page.contains("enctype=\"multipart/form-data\""), "{page}");
    assert!(
        page.contains("<input name=\"csrf\" type=\"hidden\" value=\"token\">"),
        "{page}"
    );
    assert!(page.contains("action=\"/notes/import\""), "{page}");
    assert!(page.contains(": title."), "{page}");
}
