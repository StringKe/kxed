use kxed_livecell::fly::resource::transfer::ExportSheetPayload;
use kxed_utils::text::sanitize_spreadsheet_cell;
use std::collections::BTreeSet;

const EXCEL_MAX_SHEET_NAME_CHARS: usize = 31;

/// 无 `rust_xlsxwriter` feature 时的纯 Rust 零依赖 OOXML `.xlsx` 多 Sheet 编码器（ZIP Store + 标准 CRC32）。
pub(crate) fn encode_xlsx_workbook(
    sheets: &[ExportSheetPayload],
    sanitize_formulas: bool,
) -> Result<Vec<u8>, String> {
    if sheets.is_empty() {
        return Err("xlsx export requires at least one sheet".to_owned());
    }
    let mut used_names = BTreeSet::new();
    let mut sheet_names = Vec::with_capacity(sheets.len());
    let mut sheet_xmls = Vec::with_capacity(sheets.len());

    for sheet in sheets {
        let safe_name = unique_sheet_name(&sheet.name, &mut used_names);
        sheet_names.push(safe_name);
        sheet_xmls.push(build_worksheet_xml(sheet, sanitize_formulas));
    }

    let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(sheets.len() + 4);
    entries.push((
        "[Content_Types].xml".to_owned(),
        build_content_types(sheets.len()).into_bytes(),
    ));
    entries.push(("_rels/.rels".to_owned(), build_root_rels().into_bytes()));
    entries.push((
        "xl/workbook.xml".to_owned(),
        build_workbook_xml(&sheet_names).into_bytes(),
    ));
    entries.push((
        "xl/_rels/workbook.xml.rels".to_owned(),
        build_workbook_rels(sheets.len()).into_bytes(),
    ));
    for (idx, xml) in sheet_xmls.into_iter().enumerate() {
        entries.push((
            format!("xl/worksheets/sheet{}.xml", idx + 1),
            xml.into_bytes(),
        ));
    }

    Ok(pack_zip_store(&entries))
}

fn build_content_types(sheet_count: usize) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#,
    );
    for idx in 1..=sheet_count {
        out.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{idx}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        ));
    }
    out.push_str("</Types>");
    out
}

fn build_root_rels() -> String {
    String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    )
}

fn build_workbook_xml(sheet_names: &[String]) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#,
    );
    for (idx, name) in sheet_names.iter().enumerate() {
        let id = idx + 1;
        out.push_str(&format!(
            r#"<sheet name="{}" sheetId="{id}" r:id="rId{id}"/>"#,
            xml_escape(name)
        ));
    }
    out.push_str("</sheets></workbook>");
    out
}

fn build_workbook_rels(sheet_count: usize) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for idx in 1..=sheet_count {
        out.push_str(&format!(
            r#"<Relationship Id="rId{idx}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{idx}.xml"/>"#
        ));
    }
    out.push_str("</Relationships>");
    out
}

fn build_worksheet_xml(sheet: &ExportSheetPayload, sanitize_formulas: bool) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    let headers: Vec<&str> = sheet.columns.iter().map(|col| col.name.as_str()).collect();
    append_row(&mut out, 1, headers.into_iter(), sanitize_formulas);
    for (offset, row) in sheet.rows.iter().enumerate() {
        append_row(
            &mut out,
            offset + 2,
            row.iter().map(String::as_str),
            sanitize_formulas,
        );
    }
    out.push_str("</sheetData></worksheet>");
    out
}

fn append_row<'a>(
    out: &mut String,
    row_index: usize,
    cells: impl Iterator<Item = &'a str>,
    sanitize_formulas: bool,
) {
    out.push_str(&format!(r#"<row r="{row_index}">"#));
    for (col_index, raw) in cells.enumerate() {
        if raw.is_empty() {
            continue;
        }
        let col_ref = column_letters(col_index);
        let safe = if sanitize_formulas {
            sanitize_spreadsheet_cell(raw)
        } else {
            raw.to_owned()
        };
        out.push_str(&format!(
            r#"<c r="{col_ref}{row_index}" t="inlineStr"><is><t>{}</t></is></c>"#,
            xml_escape(&safe)
        ));
    }
    out.push_str("</row>");
}

fn column_letters(mut index: usize) -> String {
    let mut letters = Vec::new();
    loop {
        let rem = (index % 26) as u8;
        letters.push((b'A' + rem) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    letters.into_iter().rev().collect()
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn unique_sheet_name(raw: &str, used: &mut BTreeSet<String>) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !matches!(ch, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('\'');
    let base = if trimmed.is_empty() {
        "Sheet".to_owned()
    } else {
        trimmed
            .chars()
            .take(EXCEL_MAX_SHEET_NAME_CHARS)
            .collect::<String>()
    };
    if used.insert(base.to_lowercase()) {
        return base;
    }
    for suffix in 2..=999 {
        let tag = format!("_{suffix}");
        let keep = EXCEL_MAX_SHEET_NAME_CHARS.saturating_sub(tag.len());
        let candidate = format!("{}{tag}", base.chars().take(keep).collect::<String>());
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
    format!("Sheet_{}", used.len() + 1)
}

fn pack_zip_store(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut archive = Vec::new();
    let mut central = Vec::new();

    for (name, data) in entries {
        let offset = archive.len() as u32;
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;

        archive.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        archive.extend_from_slice(&20_u16.to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes());
        archive.extend_from_slice(&crc.to_le_bytes());
        archive.extend_from_slice(&size.to_le_bytes());
        archive.extend_from_slice(&size.to_le_bytes());
        archive.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes());
        archive.extend_from_slice(name_bytes);
        archive.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let central_offset = archive.len() as u32;
    let central_size = central.len() as u32;
    let count = entries.len() as u16;
    archive.extend_from_slice(&central);

    archive.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&central_size.to_le_bytes());
    archive.extend_from_slice(&central_offset.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
