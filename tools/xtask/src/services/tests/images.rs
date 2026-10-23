use super::{
    FAKETIME_IMAGE, MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE, PG_FAKETIME_IMAGE, REDIS_FAKETIME_IMAGE,
    TIDB_FAKETIME_IMAGE,
};
use crate::services::images::{build_args, hold_commands, hold_name};

#[test]
fn missing_tool_images_are_built_by_their_compose_service_names() {
    assert_eq!(
        build_args(&[NETFILTER_IMAGE, FAKETIME_IMAGE]).join(" "),
        "compose --profile tools build netfilter valkey-faketime"
    );
    assert_eq!(
        build_args(&[PG_FAKETIME_IMAGE, MYSQL_FAKETIME_IMAGE, TIDB_FAKETIME_IMAGE]).join(" "),
        "compose --profile tools build postgres-faketime mysql-faketime tidb-faketime"
    );
}

#[test]
fn every_tool_image_gets_a_stopped_hold_container_named_after_its_service() {
    for (image, service) in [
        (NETFILTER_IMAGE, "netfilter"),
        (FAKETIME_IMAGE, "valkey-faketime"),
        (REDIS_FAKETIME_IMAGE, "redis-faketime"),
        (PG_FAKETIME_IMAGE, "postgres-faketime"),
        (MYSQL_FAKETIME_IMAGE, "mysql-faketime"),
        (TIDB_FAKETIME_IMAGE, "tidb-faketime"),
    ] {
        let name = format!("kxed-test-image-hold-{service}");
        assert_eq!(hold_name(image), name);
        let commands = hold_commands(image, "sha256:new", None);
        assert_eq!(
            commands,
            [["create", "--name", name.as_str(), image, "true"]]
        );
    }
}

#[test]
fn a_hold_on_the_current_image_is_kept_and_a_stale_one_is_replaced() {
    assert!(hold_commands(FAKETIME_IMAGE, "sha256:same", Some("sha256:same")).is_empty());
    let name = hold_name(FAKETIME_IMAGE);
    assert_eq!(
        hold_commands(FAKETIME_IMAGE, "sha256:new", Some("sha256:old")),
        [
            vec!["rm", name.as_str()],
            vec!["create", "--name", name.as_str(), FAKETIME_IMAGE, "true"],
        ]
    );
}
