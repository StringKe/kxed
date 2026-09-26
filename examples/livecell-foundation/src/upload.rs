use kxed::plugins::livecell::{UploadHandler, UploadRequest, UploadedFile};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

pub(crate) const MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_STORED_BYTES: usize = 64 * 1024 * 1024;

/// 进程内演示存储：每个 page 字段只留最后一次上传，超出总预算时淘汰最早的条目，
/// 匿名页面反复上传也不会让常驻内存无界增长。
#[derive(Default)]
pub(crate) struct UploadStore {
    files: HashMap<String, Vec<u8>>,
    order: VecDeque<String>,
    bytes: usize,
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
        while self.bytes + request.bytes.len() > MAX_STORED_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.bytes -= self.files.remove(&oldest).map_or(0, |bytes| bytes.len());
        }
        let size = request.bytes.len();
        self.bytes += size;
        self.order.push_back(token.clone());
        self.files.insert(token.clone(), request.bytes);
        Ok(UploadedFile {
            token,
            name: request.name,
            content_type: content_type.to_owned(),
            size: size as u64,
        })
    }

    fn remove(&mut self, token: &str) {
        if let Some(bytes) = self.files.remove(token) {
            self.bytes -= bytes.len();
            self.order.retain(|entry| entry != token);
        }
    }

    #[cfg(test)]
    pub(crate) fn stored_bytes(&self) -> usize {
        self.bytes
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
        async move { store.lock().expect("upload store").accept(request) }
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
