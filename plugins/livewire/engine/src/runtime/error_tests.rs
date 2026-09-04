use super::{MountError, RuntimeError};
use std::error::Error as _;

/// 错误是给使用者看的：Display 必须是可读句子而不是 Debug 输出，嵌套错误必须保住 source() 链。
#[test]
fn errors_render_readable_sentences_and_keep_the_source_chain() {
    assert_eq!(
        MountError::DuplicatePath("/dashboard".to_string()).to_string(),
        "livewire page path /dashboard is already mounted"
    );
    assert_eq!(
        RuntimeError::Revision {
            expected: 7,
            actual: 4,
        }
        .to_string(),
        "livewire revision mismatch: expected 7, received 4"
    );

    let page_not_found = RuntimeError::PageNotFound;
    assert_ne!(
        page_not_found.to_string(),
        format!("{page_not_found:?}"),
        "Display must not fall back to Debug"
    );
    assert!(page_not_found.source().is_none());

    let nested = RuntimeError::Navigation(MountError::NotFound);
    assert_eq!(
        nested.to_string(),
        "livewire navigation failed: no livewire page is mounted at the requested path"
    );
    assert_eq!(
        nested
            .source()
            .expect("navigation carries the mount error as its source")
            .to_string(),
        MountError::NotFound.to_string()
    );
}
