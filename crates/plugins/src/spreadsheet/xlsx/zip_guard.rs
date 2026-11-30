use crate::spreadsheet::SpreadsheetError;
use std::io::{Cursor, Read, Seek, SeekFrom};

const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const ZIP64_LOCATOR_SIG: [u8; 4] = [0x50, 0x4b, 0x06, 0x07];
const ZIP64_EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x06, 0x06];
const CD_HEADER_SIG: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LOCAL_HEADER_SIG: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const MAX_ZIP_ENTRIES: u64 = 2_048;
const MAX_EOCD_COMMENT: usize = 65_535;
const RATIO_CHECK_MIN_BYTES: u64 = 1024 * 1024;

/// ZIP 容器安全预检摘要。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZipInspection {
    pub entry_count: u64,
    pub total_compressed_bytes: u64,
    pub total_uncompressed_bytes: u64,
}

/// 纯 Rust ZIP 预检：在解压任何条目之前解析 EOCD、ZIP64 与 Central Directory，拦截超量解压与压缩炸弹。
pub fn inspect_zip_bytes(
    bytes: &[u8],
    max_decompressed_bytes: u64,
    max_compression_ratio: u32,
) -> Result<ZipInspection, SpreadsheetError> {
    inspect_zip_reader(
        &mut Cursor::new(bytes),
        max_decompressed_bytes,
        max_compression_ratio,
    )
}

/// 基于 `Read + Seek` 的低内存 ZIP 预检：按需定位 EOCD、Central Directory 与 Local Header，不整包读入内存。
pub(crate) fn inspect_zip_reader<R: Read + Seek>(
    reader: &mut R,
    max_decompressed_bytes: u64,
    max_compression_ratio: u32,
) -> Result<ZipInspection, SpreadsheetError> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    if file_len < 22 {
        return Err(zip_bomb(
            "archive is truncated before ZIP end-of-central-directory record",
        ));
    }
    let tail_len = file_len.min((22 + MAX_EOCD_COMMENT) as u64) as usize;
    let tail_start = file_len - tail_len as u64;
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0_u8; tail_len];
    reader.read_exact(&mut tail)?;

    let rel_eocd = find_eocd(&tail)
        .ok_or_else(|| zip_bomb("missing ZIP end-of-central-directory signature"))?;
    let eocd_pos = tail_start + rel_eocd as u64;
    let (entry_count, cd_size, cd_offset) =
        resolve_central_directory(reader, &tail, rel_eocd, eocd_pos, file_len)?;
    if entry_count > MAX_ZIP_ENTRIES {
        return Err(zip_bomb(format!(
            "archive entry count {entry_count} exceeds limit {MAX_ZIP_ENTRIES}"
        )));
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|end| *end <= file_len)
        .ok_or_else(|| zip_bomb("central directory exceeds archive length"))?;

    let mut cursor = cd_offset;
    let mut total_compressed: u64 = 0;
    let mut total_uncompressed: u64 = 0;
    let mut cd_header = [0_u8; 46];
    let mut extra_buf = Vec::new();
    for _ in 0..entry_count {
        let header_end = cursor
            .checked_add(46)
            .filter(|end| *end <= cd_end)
            .ok_or_else(|| zip_bomb("corrupted central directory entry"))?;
        reader.seek(SeekFrom::Start(cursor))?;
        reader.read_exact(&mut cd_header)?;
        if cd_header[0..4] != CD_HEADER_SIG {
            return Err(zip_bomb("corrupted central directory entry"));
        }
        let flags = read_u16(&cd_header, 8);
        let compressed_32 = u64::from(read_u32(&cd_header, 20));
        let uncompressed_32 = u64::from(read_u32(&cd_header, 24));
        let name_len = u64::from(read_u16(&cd_header, 28));
        let extra_len = usize::from(read_u16(&cd_header, 30));
        let comment_len = u64::from(read_u16(&cd_header, 32));
        let local_offset_32 = u64::from(read_u32(&cd_header, 42));
        let extra_start = header_end
            .checked_add(name_len)
            .ok_or_else(|| zip_bomb("central directory extra field overflows"))?;
        let extra_end = extra_start
            .checked_add(extra_len as u64)
            .ok_or_else(|| zip_bomb("central directory extra field overflows"))?;
        let next_cursor = extra_end
            .checked_add(comment_len)
            .filter(|end| *end <= cd_end)
            .ok_or_else(|| zip_bomb("central directory entry exceeds directory bounds"))?;
        if extra_len > 0 {
            extra_buf.resize(extra_len, 0);
            reader.seek(SeekFrom::Start(extra_start))?;
            reader.read_exact(&mut extra_buf)?;
        }
        let extra = if extra_len > 0 {
            &extra_buf[..extra_len]
        } else {
            &[]
        };
        let (uncompressed, compressed, local_offset) =
            parse_zip64_extra(extra, uncompressed_32, compressed_32, local_offset_32)?;
        verify_local_header(
            reader,
            file_len,
            local_offset,
            flags,
            uncompressed,
            max_decompressed_bytes,
        )?;
        total_compressed = total_compressed
            .checked_add(compressed)
            .ok_or_else(|| zip_bomb("compressed byte total overflows u64"))?;
        total_uncompressed = total_uncompressed
            .checked_add(uncompressed)
            .ok_or_else(|| zip_bomb("uncompressed byte total overflows u64"))?;
        if total_uncompressed > max_decompressed_bytes {
            return Err(zip_bomb(format!(
                "decompressed size {total_uncompressed} exceeds limit {max_decompressed_bytes}"
            )));
        }
        cursor = next_cursor;
    }
    if total_uncompressed > RATIO_CHECK_MIN_BYTES {
        if total_compressed == 0 {
            return Err(zip_bomb("non-empty archive declares zero compressed bytes"));
        }
        let ratio = total_uncompressed / total_compressed;
        if ratio > u64::from(max_compression_ratio) {
            return Err(zip_bomb(format!(
                "compression ratio {ratio}x exceeds limit {max_compression_ratio}x"
            )));
        }
    }
    Ok(ZipInspection {
        entry_count,
        total_compressed_bytes: total_compressed,
        total_uncompressed_bytes: total_uncompressed,
    })
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    let min_start = bytes.len().saturating_sub(22 + MAX_EOCD_COMMENT);
    let max_start = bytes.len().checked_sub(22)?;
    for pos in (min_start..=max_start).rev() {
        if bytes[pos..pos + 4] == EOCD_SIG {
            let comment_len = usize::from(read_u16(bytes, pos + 20));
            if pos + 22 + comment_len == bytes.len() {
                return Some(pos);
            }
        }
    }
    None
}

fn resolve_central_directory<R: Read + Seek>(
    reader: &mut R,
    tail: &[u8],
    rel_eocd: usize,
    eocd_pos: u64,
    file_len: u64,
) -> Result<(u64, u64, u64), SpreadsheetError> {
    let entries_16 = read_u16(tail, rel_eocd + 10);
    let cd_size_32 = read_u32(tail, rel_eocd + 12);
    let cd_offset_32 = read_u32(tail, rel_eocd + 16);
    let needs_zip64 = entries_16 == u16::MAX || cd_size_32 == u32::MAX || cd_offset_32 == u32::MAX;
    if !needs_zip64 {
        return Ok((
            u64::from(entries_16),
            u64::from(cd_size_32),
            u64::from(cd_offset_32),
        ));
    }
    if eocd_pos < 20 {
        return Err(zip_bomb(
            "ZIP64 sentinel present without valid ZIP64 locator",
        ));
    }
    let mut locator = [0_u8; 20];
    reader.seek(SeekFrom::Start(eocd_pos - 20))?;
    reader.read_exact(&mut locator)?;
    if locator[0..4] != ZIP64_LOCATOR_SIG {
        return Err(zip_bomb(
            "ZIP64 sentinel present without valid ZIP64 locator",
        ));
    }
    let zip64_offset = read_u64(&locator, 8);
    if zip64_offset
        .checked_add(56)
        .filter(|end| *end <= file_len)
        .is_none()
    {
        return Err(zip_bomb("corrupted ZIP64 EOCD record"));
    }
    let mut zip64_eocd = [0_u8; 56];
    reader.seek(SeekFrom::Start(zip64_offset))?;
    reader.read_exact(&mut zip64_eocd)?;
    if zip64_eocd[0..4] != ZIP64_EOCD_SIG {
        return Err(zip_bomb("corrupted ZIP64 EOCD record"));
    }
    let entries = read_u64(&zip64_eocd, 32);
    let cd_size = read_u64(&zip64_eocd, 40);
    let cd_offset = read_u64(&zip64_eocd, 48);
    Ok((entries, cd_size, cd_offset))
}

fn parse_zip64_extra(
    extra: &[u8],
    mut uncompressed: u64,
    mut compressed: u64,
    mut local_offset: u64,
) -> Result<(u64, u64, u64), SpreadsheetError> {
    let mut pos = 0;
    while pos + 4 <= extra.len() {
        let header_id = read_u16(extra, pos);
        let data_size = usize::from(read_u16(extra, pos + 2));
        pos += 4;
        if pos + data_size > extra.len() {
            return Err(zip_bomb("malformed ZIP extra field length"));
        }
        if header_id == 0x0001 {
            let mut cursor = pos;
            let end = pos + data_size;
            if uncompressed == u64::from(u32::MAX) && cursor + 8 <= end {
                uncompressed = read_u64(extra, cursor);
                cursor += 8;
            }
            if compressed == u64::from(u32::MAX) && cursor + 8 <= end {
                compressed = read_u64(extra, cursor);
                cursor += 8;
            }
            if local_offset == u64::from(u32::MAX) && cursor + 8 <= end {
                local_offset = read_u64(extra, cursor);
            }
        }
        pos += data_size;
    }
    Ok((uncompressed, compressed, local_offset))
}

fn verify_local_header<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    local_offset: u64,
    cd_flags: u16,
    cd_uncompressed: u64,
    max_decompressed_bytes: u64,
) -> Result<(), SpreadsheetError> {
    if local_offset
        .checked_add(30)
        .filter(|end| *end <= file_len)
        .is_none()
    {
        return Err(zip_bomb("corrupted local file header"));
    }
    let mut local = [0_u8; 30];
    reader.seek(SeekFrom::Start(local_offset))?;
    reader.read_exact(&mut local)?;
    if local[0..4] != LOCAL_HEADER_SIG {
        return Err(zip_bomb("corrupted local file header"));
    }
    let has_descriptor = (cd_flags & 0x0008) != 0;
    if !has_descriptor {
        let local_uncompressed = u64::from(read_u32(&local, 22));
        if local_uncompressed != u64::from(u32::MAX) {
            if local_uncompressed > max_decompressed_bytes {
                return Err(zip_bomb(format!(
                    "local header declares {local_uncompressed} bytes exceeding limit {max_decompressed_bytes}"
                )));
            }
            if local_uncompressed != cd_uncompressed && cd_uncompressed < u64::from(u32::MAX) {
                return Err(zip_bomb(
                    "local header size conflicts with central directory",
                ));
            }
        }
    }
    Ok(())
}

fn zip_bomb(reason: impl Into<String>) -> SpreadsheetError {
    SpreadsheetError::ZipBomb {
        reason: reason.into(),
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ])
}
