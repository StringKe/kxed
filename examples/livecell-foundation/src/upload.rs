use kxed::plugins::livecell::{UploadError, UploadHandler, UploadRequest, UploadedFile};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

pub(crate) const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_STORED_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_STORED_ENTRIES: usize = 4096;

/// 进程内演示存储：每个 page 字段只留最后一次上传，超出字节或条目预算时淘汰最早的条目。
/// 条目数单独设限，因为 3 字节的 JPEG 头几乎不占字节预算，key 与表项开销却照样累积。
#[derive(Default)]
pub(crate) struct UploadStore {
    files: HashMap<String, Stored>,
    order: BTreeMap<u64, String>,
    next: u64,
    bytes: usize,
}

struct Stored {
    sequence: u64,
    bytes: Vec<u8>,
}

impl UploadStore {
    pub(crate) fn accept(&mut self, request: UploadRequest) -> Result<UploadedFile, String> {
        if request.bytes.len() > MAX_UPLOAD_BYTES {
            return Err(format!("image exceeds {MAX_UPLOAD_BYTES} bytes"));
        }
        // 客户端声明的 content type 不可信，只按文件头判定。
        let content_type =
            image_type(&request.bytes).ok_or("not a PNG, JPEG, GIF or WebP image")?;
        let token = format!("memory:{}/{}", request.page, request.field);
        self.remove(&token);
        while self.files.len() >= MAX_STORED_ENTRIES
            || self.bytes + request.bytes.len() > MAX_STORED_BYTES
        {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.bytes -= self
                .files
                .remove(&oldest)
                .map_or(0, |stored| stored.bytes.len());
        }
        let size = request.bytes.len();
        let sequence = self.next;
        self.next += 1;
        self.bytes += size;
        self.order.insert(sequence, token.clone());
        let stored = Stored {
            sequence,
            bytes: request.bytes,
        };
        self.files.insert(token.clone(), stored);
        Ok(UploadedFile {
            token,
            name: request.name,
            content_type: content_type.to_owned(),
            size: size as u64,
        })
    }

    fn remove(&mut self, token: &str) {
        if let Some(stored) = self.files.remove(token) {
            self.bytes -= stored.bytes.len();
            self.order.remove(&stored.sequence);
        }
    }

    #[cfg(test)]
    pub(crate) fn stored_bytes(&self) -> usize {
        self.bytes
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, token: &str) -> bool {
        self.files.contains_key(token)
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> usize {
        self.files.len()
    }
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

pub(crate) fn handler() -> UploadHandler {
    let store = Arc::new(Mutex::new(UploadStore::default()));
    UploadHandler::new(move |request| {
        let store = store.clone();
        async move {
            store
                .lock()
                .expect("upload store")
                .accept(request)
                .map_err(UploadError::from)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::plugins::livecell::Viewer;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    fn request(page: &str, name: &str, declared: &str, bytes: Vec<u8>) -> UploadRequest {
        UploadRequest {
            page: page.to_owned(),
            field: "avatar".to_owned(),
            name: name.to_owned(),
            content_type: declared.to_owned(),
            bytes,
            viewer: Viewer::default(),
        }
    }

    fn png(size: usize) -> Vec<u8> {
        let mut bytes = PNG.to_vec();
        bytes.resize(size, 0);
        bytes
    }

    #[test]
    fn declared_type_is_ignored_and_content_decides() {
        let mut store = UploadStore::default();
        let forged = request("p", "a.png", "image/png", b"#!/bin/sh".to_vec());
        assert!(store.accept(forged).is_err());
        let real = store
            .accept(request("p", "a.bin", "application/octet-stream", png(64)))
            .unwrap();
        assert_eq!(real.content_type, "image/png");
        assert_eq!(real.size, 64);
    }

    #[test]
    fn oversized_upload_is_rejected() {
        let mut store = UploadStore::default();
        let upload = request("p", "big.png", "image/png", png(MAX_UPLOAD_BYTES + 1));
        assert!(store.accept(upload).is_err());
        assert_eq!(store.stored_bytes(), 0);
    }

    #[test]
    fn repeated_uploads_stay_within_the_memory_budget() {
        let mut store = UploadStore::default();
        for index in 0..64 {
            let name = format!("{index}.png");
            let page = format!("page-{}", index % 8);
            store
                .accept(request(&page, &name, "image/png", png(MAX_UPLOAD_BYTES)))
                .unwrap();
            assert!(store.stored_bytes() <= MAX_STORED_BYTES);
        }
    }

    #[test]
    fn tiny_uploads_from_fresh_pages_stay_within_the_entry_budget() {
        let mut store = UploadStore::default();
        let jpeg = || vec![0xff, 0xd8, 0xff];
        for index in 0..MAX_STORED_ENTRIES + 8 {
            let page = format!("page-{index}");
            store
                .accept(request(&page, "a.jpg", "image/jpeg", jpeg()))
                .unwrap();
            assert!(store.entries() <= MAX_STORED_ENTRIES);
        }
        assert!(!store.contains("memory:page-7/avatar"));
        assert!(store.contains("memory:page-8/avatar"));
        store
            .accept(request("page-8", "b.jpg", "image/jpeg", jpeg()))
            .unwrap();
        store
            .accept(request("fresh", "c.jpg", "image/jpeg", jpeg()))
            .unwrap();
        assert!(store.contains("memory:page-8/avatar"));
        assert!(!store.contains("memory:page-9/avatar"));
        assert_eq!(store.entries(), MAX_STORED_ENTRIES);
        assert_eq!(store.stored_bytes(), 3 * MAX_STORED_ENTRIES);
    }

    #[test]
    fn a_field_keeps_only_its_latest_upload() {
        let mut store = UploadStore::default();
        store
            .accept(request("p", "one.png", "image/png", png(100)))
            .unwrap();
        let second = store
            .accept(request("p", "two.png", "image/png", png(40)))
            .unwrap();
        assert_eq!(second.name, "two.png");
        assert_eq!(store.stored_bytes(), 40);
    }
}
