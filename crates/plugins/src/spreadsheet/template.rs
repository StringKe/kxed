use crate::spreadsheet::csv::{CsvOptions, CsvWriter};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::xlsx::{XlsxOptions, XlsxWriter};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::ColumnFormat;
use crate::spreadsheet::{CellValue, ColumnSpec, SpreadsheetError, TabularFormat, TabularSchema};

#[cfg(feature = "spreadsheet-xlsx")]
use rust_xlsxwriter::{Color, DataValidation, Format, Note};

/// 导入模板生成选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateOptions {
    pub include_example_row: bool,
    pub mark_required: bool,
    pub include_guide_sheet: bool,
    pub guide_sheet_name: String,
    pub use_keys_as_headers: bool,
    pub sanitize_formulas: bool,
    pub write_bom: bool,
}

impl Default for TemplateOptions {
    fn default() -> Self {
        Self {
            include_example_row: true,
            mark_required: true,
            include_guide_sheet: true,
            guide_sheet_name: "填写说明".to_owned(),
            use_keys_as_headers: false,
            sanitize_formulas: true,
            write_bom: true,
        }
    }
}

impl TemplateOptions {
    pub fn with_example_row(mut self, include_example_row: bool) -> Self {
        self.include_example_row = include_example_row;
        self
    }

    pub fn with_required_markers(mut self, mark_required: bool) -> Self {
        self.mark_required = mark_required;
        self
    }

    pub fn with_guide_sheet(mut self, include_guide_sheet: bool) -> Self {
        self.include_guide_sheet = include_guide_sheet;
        self
    }

    pub fn with_guide_sheet_name(mut self, name: impl Into<String>) -> Self {
        self.guide_sheet_name = name.into();
        self
    }

    pub fn with_keys_as_headers(mut self, use_keys_as_headers: bool) -> Self {
        self.use_keys_as_headers = use_keys_as_headers;
        self
    }
}

impl TabularSchema {
    /// 一键生成标准空白导入模板（含表头、必填标注与示例行；XLSX 自动附加说明 Sheet、单元格批注与下拉校验）。
    pub fn render_template(&self, format: TabularFormat) -> Result<Vec<u8>, SpreadsheetError> {
        self.render_template_with(format, &TemplateOptions::default())
    }

    /// 按自定义选项生成标准导入模板。
    pub fn render_template_with(
        &self,
        format: TabularFormat,
        options: &TemplateOptions,
    ) -> Result<Vec<u8>, SpreadsheetError> {
        if self.columns.is_empty() {
            return Err(SpreadsheetError::EmptyHeader);
        }
        match format {
            TabularFormat::Csv => render_csv_template(self, options),
            TabularFormat::Xlsx => render_xlsx_template(self, options),
        }
    }
}

fn header_label(column: &ColumnSpec, options: &TemplateOptions) -> String {
    let base = if options.use_keys_as_headers {
        column.key.as_str()
    } else {
        column.title.as_str()
    };
    if options.mark_required && column.required {
        format!("{base} *")
    } else {
        base.to_owned()
    }
}

fn example_cells(schema: &TabularSchema) -> Option<Vec<CellValue>> {
    let has_any = schema.columns.iter().any(|column| column.example.is_some());
    if !has_any {
        return None;
    }
    Some(
        schema
            .columns
            .iter()
            .map(|column| match &column.example {
                Some(example) => CellValue::Text(example.clone()),
                None => CellValue::Empty,
            })
            .collect(),
    )
}

fn render_csv_template(
    schema: &TabularSchema,
    options: &TemplateOptions,
) -> Result<Vec<u8>, SpreadsheetError> {
    let csv_options = CsvOptions::default()
        .with_bom(options.write_bom)
        .with_formula_sanitization(options.sanitize_formulas);
    let mut writer = CsvWriter::new(Vec::new(), csv_options);
    let headers: Vec<String> = schema
        .columns
        .iter()
        .map(|column| header_label(column, options))
        .collect();
    writer.write_header(&headers)?;
    if options.include_example_row {
        if let Some(example) = example_cells(schema) {
            writer.write_row(&example)?;
        }
    }
    writer.into_inner()
}

#[cfg(feature = "spreadsheet-xlsx")]
fn render_xlsx_template(
    schema: &TabularSchema,
    options: &TemplateOptions,
) -> Result<Vec<u8>, SpreadsheetError> {
    let xlsx_options = XlsxOptions::default()
        .with_constant_memory(false)
        .with_formula_sanitization(options.sanitize_formulas);
    let mut writer = XlsxWriter::new(xlsx_options);
    let headers: Vec<String> = schema
        .columns
        .iter()
        .map(|column| header_label(column, options))
        .collect();
    let formats: Vec<ColumnFormat> = schema
        .columns
        .iter()
        .map(|column| column.format.clone())
        .collect();
    let widths: Vec<f64> = schema
        .columns
        .iter()
        .map(|column| column.width.unwrap_or(20.0))
        .collect();
    writer.begin_raw_sheet(&schema.name, &headers, &formats, &widths)?;
    decorate_template_sheet(schema, options, &mut writer)?;
    if options.include_example_row {
        if let Some(example) = example_cells(schema) {
            writer.write_row(&example)?;
        }
    }
    if options.include_guide_sheet {
        write_guide_sheet(schema, options, &mut writer)?;
    }
    writer.finish_bytes()
}

#[cfg(feature = "spreadsheet-xlsx")]
fn decorate_template_sheet(
    schema: &TabularSchema,
    options: &TemplateOptions,
    writer: &mut XlsxWriter,
) -> Result<(), SpreadsheetError> {
    let worksheet = writer.active_worksheet_mut()?;
    let required_header = Format::new()
        .set_bold()
        .set_font_color(Color::RGB(0xB91C1C))
        .set_background_color(Color::RGB(0xFEF2F2));
    for (index, column) in schema.columns.iter().enumerate() {
        let col = u16::try_from(index).map_err(|_| {
            SpreadsheetError::WorkbookWrite("template column index overflow".to_owned())
        })?;
        if column.required && options.mark_required {
            let label = header_label(column, options);
            worksheet
                .write_string_with_format(0, col, &label, &required_header)
                .map_err(|error| SpreadsheetError::WorkbookWrite(error.to_string()))?;
        }
        if let Some(description) = &column.description {
            let note = Note::new(description);
            worksheet
                .insert_note(0, col, &note)
                .map_err(|error| SpreadsheetError::WorkbookWrite(error.to_string()))?;
        }
        if !column.allowed_values.is_empty() {
            let validation = DataValidation::new()
                .allow_list_strings(&column.allowed_values)
                .map_err(|error| SpreadsheetError::WorkbookWrite(error.to_string()))?;
            worksheet
                .add_data_validation(1, col, 1000, col, &validation)
                .map_err(|error| SpreadsheetError::WorkbookWrite(error.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(feature = "spreadsheet-xlsx")]
fn write_guide_sheet(
    schema: &TabularSchema,
    options: &TemplateOptions,
    writer: &mut XlsxWriter,
) -> Result<(), SpreadsheetError> {
    let guide_headers = vec![
        "列名".to_owned(),
        "字段键".to_owned(),
        "是否必填".to_owned(),
        "可选值".to_owned(),
        "示例值".to_owned(),
        "说明".to_owned(),
    ];
    let guide_formats = vec![ColumnFormat::Text; guide_headers.len()];
    let guide_widths = vec![18.0, 18.0, 12.0, 24.0, 20.0, 40.0];
    writer.begin_raw_sheet(
        &options.guide_sheet_name,
        &guide_headers,
        &guide_formats,
        &guide_widths,
    )?;
    for column in &schema.columns {
        let required_text = if column.required { "必填" } else { "选填" };
        let allowed = column.allowed_values.join(" / ");
        writer.write_row(&[
            CellValue::Text(column.title.clone()),
            CellValue::Text(column.key.clone()),
            CellValue::Text(required_text.to_owned()),
            CellValue::Text(allowed),
            CellValue::Text(column.example.clone().unwrap_or_default()),
            CellValue::Text(column.description.clone().unwrap_or_default()),
        ])?;
    }
    for note in &schema.notes {
        writer.write_row(&[
            CellValue::Text("备注".to_owned()),
            CellValue::Empty,
            CellValue::Empty,
            CellValue::Empty,
            CellValue::Empty,
            CellValue::Text(note.clone()),
        ])?;
    }
    Ok(())
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
fn render_xlsx_template(
    _schema: &TabularSchema,
    _options: &TemplateOptions,
) -> Result<Vec<u8>, SpreadsheetError> {
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx template rendering requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}
