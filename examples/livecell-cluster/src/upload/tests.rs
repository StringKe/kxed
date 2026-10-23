use super::*;
use kxed::plugins::livecell::Viewer;
use std::sync::atomic::{AtomicU64, Ordering};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "kxed-livecell-cluster-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        Self(std::env::temp_dir().join(name).join("shared"))
    }

    fn files(&self) -> Vec<PathBuf> {
        let root = self.0.parent().unwrap();
        let mut pending = vec![root.to_path_buf()];
        let mut files = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path)
                } else {
                    files.push(path)
                }
            }
        }
        files
    }

    fn store(&self, page: &str, name: &str, bytes: &[u8]) -> LiveResult<UploadedFile> {
        store(&self.0, &key(), request(page, name, bytes))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn key() -> UploadTokenKey {
    UploadTokenKey::from_secret(&[7; 32]).unwrap()
}

fn request(page: &str, name: &str, bytes: &[u8]) -> UploadRequest {
    UploadRequest {
        page: page.to_owned(),
        field: "field:avatar".to_owned(),
        name: name.to_owned(),
        content_type: "image/png".to_owned(),
        bytes: bytes.to_vec(),
        viewer: Viewer::default(),
    }
}

#[test]
fn upload_size_is_bounded() {
    let scratch = Scratch::new();
    let mut big = PNG.to_vec();
    big.resize(MAX_UPLOAD_BYTES + 1, 0);
    assert!(scratch.store("p", "a.png", &big).is_err());
    scratch.store("p", "a.png", PNG).unwrap();
    assert_eq!(std::fs::read(scratch.0.join("p-a.png")).unwrap(), PNG);
}

/// 浏览器写回的 token 只有本 key 为同一租户签发的才验得过，猜出的形状或别的租户贴来的都不行。
#[test]
fn tokens_are_signed_for_the_uploading_tenant() {
    let scratch = Scratch::new();
    let acme = Viewer::authenticated("7").with_tenant("acme");
    let mut upload = request("p", "a.png", PNG);
    upload.viewer = acme.clone();
    let token = store(&scratch.0, &key(), upload).unwrap().token;
    assert_eq!(key().open(&token, &acme), Some("shared:p-a.png"));
    let other = Viewer::authenticated("7").with_tenant("globex");
    assert_eq!(key().open(&token, &other), None);
    assert_eq!(key().open("shared:p-a.png", &acme), None);
    let forged = token.replace("p-a.png", "q-a.png");
    assert_eq!(key().open(&forged, &acme), None);
}

/// 浏览器拿到 200 之前失败的上传按 token 删除；别的租户贴来的 token 删不到它。
#[test]
fn a_discarded_upload_is_removed_only_for_its_tenant() {
    let scratch = Scratch::new();
    let acme = Viewer::authenticated("7").with_tenant("acme");
    let mut upload = request("p", "a.png", PNG);
    upload.viewer = acme.clone();
    let file = store(&scratch.0, &key(), upload).unwrap();
    let other = Viewer::authenticated("7").with_tenant("globex");
    assert!(discard(&scratch.0, &key(), &file, &other).is_err());
    assert!(scratch.0.join("p-a.png").exists());
    discard(&scratch.0, &key(), &file, &acme).unwrap();
    assert!(!scratch.0.join("p-a.png").exists());
    discard(&scratch.0, &key(), &file, &acme).unwrap();
}

#[test]
fn client_names_never_leave_the_shared_directory() {
    let scratch = Scratch::new();
    scratch.store("p", "kept.png", PNG).unwrap();
    for (page, name) in [
        ("p", "../../escaped"),
        ("../x", "a"),
        ("p", "a/../../b"),
        ("p", ".hidden"),
    ] {
        assert!(scratch.store(page, name, PNG).is_err(), "{page} {name}");
    }
    let files = scratch.files();
    assert_eq!(files, [scratch.0.join("p-kept.png")]);
}

#[test]
fn each_page_keeps_a_bounded_number_of_files() {
    let scratch = Scratch::new();
    for _ in 0..3 {
        for index in 0..MAX_FILES_PER_PAGE {
            scratch.store("p", &format!("{index}.png"), PNG).unwrap();
        }
    }
    assert_eq!(scratch.files().len(), MAX_FILES_PER_PAGE);
    assert!(scratch.store("p", "extra.png", PNG).is_err());
    scratch.store("q", "extra.png", PNG).unwrap();
}

#[test]
fn fresh_pages_cannot_grow_the_shared_directory_without_bound() {
    let scratch = Scratch::new();
    let pages = MAX_STORED_FILES / MAX_FILES_PER_PAGE + 8;
    for page in 0..pages {
        for index in 0..MAX_FILES_PER_PAGE {
            scratch
                .store(&format!("page{page}"), &format!("{index}.png"), PNG)
                .unwrap();
            assert!(scratch.files().len() <= MAX_STORED_FILES);
        }
    }
    let newest = format!("page{}-{}.png", pages - 1, MAX_FILES_PER_PAGE - 1);
    assert_eq!(std::fs::read(scratch.0.join(newest)).unwrap(), PNG);
}

/// 强制退出留下的临时文件：写入中的计入预算且不被删，超过期限的由下一次上传回收。
#[test]
fn staging_files_left_by_a_killed_process_count_and_are_reclaimed() {
    let scratch = Scratch::new();
    scratch.store("p", "old.png", PNG).unwrap();
    let writing = scratch.0.join(".q-live.png.1.2.0");
    let orphan = scratch.0.join(".q-dead.png.1.1.0");
    std::fs::File::create(&writing)
        .unwrap()
        .set_len(MAX_STORED_BYTES)
        .unwrap();
    let file = std::fs::File::create(&orphan).unwrap();
    file.set_len(MAX_STORED_BYTES).unwrap();
    file.set_modified(SystemTime::now() - STAGING_TTL * 2)
        .unwrap();

    scratch.store("r", "new.png", PNG).unwrap();

    assert!(!orphan.exists(), "an expired staging file is reclaimed");
    assert!(
        writing.exists(),
        "an in-flight staging file is never removed"
    );
    assert!(
        !scratch.0.join("p-old.png").exists(),
        "in-flight staging bytes count toward the directory budget"
    );
    assert_eq!(std::fs::read(scratch.0.join("r-new.png")).unwrap(), PNG);
}
