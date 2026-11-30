mod export;
mod import_csv;
mod import_xlsx;

use kxed_plugins::spreadsheet::{ColumnSpec, FieldIssue, MappedRow, TabularSchema};

pub(super) fn item_schema() -> TabularSchema {
    TabularSchema::new("Items")
        .column(ColumnSpec::new("code", "Code").required())
        .column(ColumnSpec::new("title", "Title").required())
}

pub(super) fn map_item(row: &MappedRow<'_>) -> Result<(String, String), Vec<FieldIssue>> {
    let code = row.required_text("code").map_err(|e| vec![e])?;
    let title = row.required_text("title").map_err(|e| vec![e])?;
    Ok((code, title))
}
