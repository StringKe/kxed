//! 轻量文件头魔数 MIME 识别与图片宽高快速探测（零全图解码）。

use std::io::Cursor;

use image::ImageReader;

/// 按 MIME 归类的高层媒体种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Other,
}

impl MediaKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "document",
            Self::Archive => "archive",
            Self::Other => "other",
        }
    }
}

/// 轻量魔数嗅探结果：真实 MIME、媒体大类与可选图片宽高。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaProbe {
    pub mime: &'static str,
    pub kind: MediaKind,
    pub dimensions: Option<(u32, u32)>,
}

/// 仅凭文件头部字节（推荐前 8 KiB）识别常见媒体魔数并提取图片宽高。
pub fn sniff_media(head: &[u8]) -> MediaProbe {
    let mime = detect_magic_mime(head);
    let kind = classify_media_kind(mime);
    let dimensions = if kind == MediaKind::Image && mime != "image/svg+xml" {
        probe_image_dimensions(head)
    } else {
        None
    };
    MediaProbe {
        mime,
        kind,
        dimensions,
    }
}

/// 仅解析图片头部尺寸，不解码像素矩阵。
pub fn probe_image_dimensions(head: &[u8]) -> Option<(u32, u32)> {
    let reader = ImageReader::new(Cursor::new(head))
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok()
}

/// 将 MIME 归类为 `MediaKind`。
pub fn classify_media_kind(mime: &str) -> MediaKind {
    let base = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if base.starts_with("image/") {
        MediaKind::Image
    } else if base.starts_with("video/") {
        MediaKind::Video
    } else if base.starts_with("audio/") {
        MediaKind::Audio
    } else if matches!(
        base.as_str(),
        "application/pdf"
            | "text/plain"
            | "text/csv"
            | "text/markdown"
            | "application/msword"
            | "application/vnd.ms-excel"
            | "application/vnd.ms-powerpoint"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    ) {
        MediaKind::Document
    } else if matches!(
        base.as_str(),
        "application/zip"
            | "application/gzip"
            | "application/x-tar"
            | "application/x-7z-compressed"
            | "application/vnd.rar"
    ) {
        MediaKind::Archive
    } else {
        MediaKind::Other
    }
}

fn detect_magic_mime(head: &[u8]) -> &'static str {
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return "image/png";
    }
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg";
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return "image/webp";
    }
    if head.starts_with(b"BM") && head.len() >= 14 {
        return "image/bmp";
    }
    if head.starts_with(b"%PDF-") {
        return "application/pdf";
    }
    if head.starts_with(&[0x50, 0x4B, 0x03, 0x04]) || head.starts_with(&[0x50, 0x4B, 0x05, 0x06]) {
        return "application/zip";
    }
    if head.starts_with(&[0x1F, 0x8B]) {
        return "application/gzip";
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        if brand == b"avif" || brand == b"avis" {
            return "image/avif";
        }
        return "video/mp4";
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return "audio/wav";
    }
    if head.starts_with(b"OggS") {
        return "audio/ogg";
    }
    if head.starts_with(b"ID3") || (head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0) {
        return "audio/mpeg";
    }
    if looks_like_svg(head) {
        return "image/svg+xml";
    }
    "application/octet-stream"
}

fn looks_like_svg(head: &[u8]) -> bool {
    let prefix = head.get(..head.len().min(512)).unwrap_or(head);
    let Ok(text) = std::str::from_utf8(prefix) else {
        return false;
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    trimmed.starts_with("<svg")
        || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
}
