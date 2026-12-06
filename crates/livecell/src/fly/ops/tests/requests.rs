use crate::fly::ops::RequestsResource;
use crate::fly::{ResourceContract, ResourceError};
use crate::sdui::Language;

#[test]
fn no_requests_render_their_own_empty_state() {
    let zh = Language::parse("zh-CN").unwrap();
    assert_eq!(
        RequestsResource::empty_heading(&Language::default()).as_deref(),
        Some("No requests yet")
    );
    assert_eq!(
        RequestsResource::empty_heading(&zh).as_deref(),
        Some("还没有请求记录")
    );
    let description = RequestsResource::empty_description(&zh).expect("a description");
    assert!(
        description.contains("本进程最近处理的业务请求"),
        "{description}"
    );
}

#[test]
fn the_page_declares_its_request_procedures() {
    let slots = RequestsResource::procedures().expect("requests declare procedures");
    assert_eq!(slots.access, Some("ops.requests.access"));
    assert_eq!(slots.list, Some("ops.requests.list"));
    assert_eq!(slots.find, Some("ops.requests.find"));
    assert_eq!(slots.create, None);
    assert_eq!(slots.update, None);
    assert_eq!(slots.delete, None);
}

#[test]
fn the_request_scope_must_name_at_least_one_valid_role() {
    let built = |operators| RequestsResource::new(operators).err();
    let none: [&str; 0] = [];
    assert_eq!(
        built(crate::fly::account::Operators::in_tenant("ops", none)),
        Some(crate::fly::account::OperatorsError::NoRoles)
    );
}

/// 详情与列表的失败种类由 procedure 转回来，页面按同一口径显示。
#[test]
fn a_missing_request_surfaces_as_not_found() {
    let error = ResourceError::operation(crate::fly::ResourceErrorKind::NotFound);
    assert!(error.is_not_found());
}
