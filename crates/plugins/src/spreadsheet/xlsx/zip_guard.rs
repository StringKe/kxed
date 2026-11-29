use crate::spreadsheet::SpreadsheetError;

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
    if bytes.len() < 22 {
        return Err(SpreadsheetError::ZipBomb {
            reason: "archive is truncated before ZIP end-of-central-directory record".to_owned(),
        });
    }
    let eocd_pos = find_eocd(bytes).ok_or_else(|| SpreadsheetError::ZipBomb {
        reason: "missing ZIP end-of-central-directory signature".to_owned(),
    })?;
    let (entry_count, cd_size, cd_offset) = resolve_central_directory(bytes, eocd_pos)?;
    if entry_count > MAX_ZIP_ENTRIES {
        return Err(SpreadsheetError::ZipBomb {
            reason: format!("archive entry count {entry_count} exceeds limit {MAX_ZIP_ENTRIES}"),
        });
    }
    let cd_start = usize::try_from(cd_offset).map_err(|_| SpreadsheetError::ZipBomb {
        reason: "central directory offset overflows memory bounds".to_owned(),
    })?;
    let cd_len = usize::try_from(cd_size).map_err(|_| SpreadsheetError::ZipBomb {
        reason: "central directory size overflows memory bounds".to_owned(),
    })?;
    let cd_end = cd_start
        .checked_add(cd_len)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| SpreadsheetError::ZipBomb {
            reason: "central directory exceeds archive length".to_owned(),
        })?;
    let mut cursor = cd_start;
    let mut total_compressed: u64 = 0;
    let mut total_uncompressed: u64 = 0;
    for _ in 0..entry_count {
        if cursor + 46 > cd_end || bytes[cursor..cursor + 4] != CD_HEADER_SIG {
            return Err(SpreadsheetError::ZipBomb {
                reason: "corrupted central directory entry".to_owned(),
            });
        }
        let flags = read_u16(bytes, cursor + 8);
        let compressed_32 = u64::from(read_u32(bytes, cursor + 20));
        let uncompressed_32 = u64::from(read_u32(bytes, cursor + 24));
        let name_len = usize::from(read_u16(bytes, cursor + 28));
        let extra_len = usize::from(read_u16(bytes, cursor + 30));
        let comment_len = usize::from(read_u16(bytes, cursor + 32));
        let local_offset_32 = u64::from(read_u32(bytes, cursor + 42));
        let extra_start = cursor + 46 + name_len;
        let extra_end =
            extra_start
                .checked_add(extra_len)
                .ok_or_else(|| SpreadsheetError::ZipBomb {
                    reason: "central directory extra field overflows".to_owned(),
                })?;
        let next_cursor = extra_end
            .checked_add(comment_len)
            .filter(|end| *end <= cd_end)
            .ok_or_else(|| SpreadsheetError::ZipBomb {
                reason: "central directory entry exceeds directory bounds".to_owned(),
            })?;
        let (uncompressed, compressed, local_offset) = parse_zip64_extra(
            &bytes[extra_start..extra_end],
            uncompressed_32,
            compressed_32,
            local_offset_32,
        )?;
        verify_local_header(
            bytes,
            local_offset,
            flags,
            uncompressed,
            max_decompressed_bytes,
        )?;
        total_compressed =
            total_compressed
                .checked_add(compressed)
                .ok_or_else(|| SpreadsheetError::ZipBomb {
                    reason: "compressed byte total overflows u64".to_owned(),
                })?;
        total_uncompressed = total_uncompressed
            .checked_add(uncompressed)
            .ok_or_else(|| SpreadsheetError::ZipBomb {
                reason: "uncompressed byte total overflows u64".to_owned(),
            })?;
        if total_uncompressed > max_decompressed_bytes {
            return Err(SpreadsheetError::ZipBomb {
                reason: format!(
                    "decompressed size {total_uncompressed} exceeds limit {max_decompressed_bytes}"
                ),
            });
        }
        cursor = next_cursor;
    }
    if total_uncompressed > RATIO_CHECK_MIN_BYTES {
        if total_compressed == 0 {
            return Err(SpreadsheetError::ZipBomb {
                reason: "non-empty archive declares zero compressed bytes".to_owned(),
            });
        }
        let ratio = total_uncompressed / total_compressed;
        if ratio > u64::from(max_compression_ratio) {
            return Err(SpreadsheetError::ZipBomb {
                reason: format!(
                    "compression ratio {ratio}x exceeds limit {max_compression_ratio}x"
                ),
            });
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

fn resolve_central_directory(
    bytes: &[u8],
    eocd_pos: usize,
) -> Result<(u64, u64, u64), SpreadsheetError> {
    let entries_16 = read_u16(bytes, eocd_pos + 10);
    let cd_size_32 = read_u32(bytes, eocd_pos + 12);
    let cd_offset_32 = read_u32(bytes, eocd_pos + 16);
    let needs_zip64 = entries_16 == u16::MAX || cd_size_32 == u32::MAX || cd_offset_32 == u32::MAX;
    if !needs_zip64 {
        return Ok((
            u64::from(entries_16),
            u64::from(cd_size_32),
            u64::from(cd_offset_32),
        ));
    }
    if eocd_pos < 20 || bytes[eocd_pos - 20..eocd_pos - 16] != ZIP64_LOCATOR_SIG {
        return Err(SpreadsheetError::ZipBomb {
            reason: "ZIP64 sentinel present without valid ZIP64 locator".to_owned(),
        });
    }
    let zip64_offset =
        usize::try_from(read_u64(bytes, eocd_pos - 12)).map_err(|_| SpreadsheetError::ZipBomb {
            reason: "ZIP64 EOCD offset overflows memory bounds".to_owned(),
        })?;
    if zip64_offset + 56 > bytes.len() || bytes[zip64_offset..zip64_offset + 4] != ZIP64_EOCD_SIG {
        return Err(SpreadsheetError::ZipBomb {
            reason: "corrupted ZIP64 EOCD record".to_owned(),
        });
    }
    let entries = read_u64(bytes, zip64_offset + 32);
    let cd_size = read_u64(bytes, zip64_offset + 40);
    let cd_offset = read_u64(bytes, zip64_offset + 48);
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
            return Err(SpreadsheetError::ZipBomb {
                reason: "malformed ZIP extra field length".to_owned(),
            });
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

fn verify_local_header(
    bytes: &[u8],
    local_offset: u64,
    cd_flags: u16,
    cd_uncompressed: u64,
    max_decompressed_bytes: u64,
) -> Result<(), SpreadsheetError> {
    let pos = usize::try_from(local_offset).map_err(|_| SpreadsheetError::ZipBomb {
        reason: "local file header offset overflows".to_owned(),
    })?;
    if pos + 30 > bytes.len() || bytes[pos..pos + 4] != LOCAL_HEADER_SIG {
        return Err(SpreadsheetError::ZipBomb {
            reason: "corrupted local file header".to_owned(),
        });
    }
    let has_descriptor = (cd_flags & 0x0008) != 0;
    if !has_descriptor {
        let local_uncompressed = u64::from(read_u32(bytes, pos + 22));
        if local_uncompressed != u64::from(u32::MAX) {
            if local_uncompressed > max_decompressed_bytes {
                return Err(SpreadsheetError::ZipBomb {
                    reason: format!(
                        "local header declares {local_uncompressed} bytes exceeding limit {max_decompressed_bytes}"
                    ),
                });
            }
            if local_uncompressed != cd_uncompressed && cd_uncompressed < u64::from(u32::MAX) {
                return Err(SpreadsheetError::ZipBomb {
                    reason: "local header size conflicts with central directory".to_owned(),
                });
            }
        }
    }
    Ok(())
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
