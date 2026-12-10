use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, ColumnMapping, EntityTypeSchema, SchemaRegistry,
};

pub(super) fn build_record_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();

    reg.register_entity(
        EntityTypeSchema::new("AdminUser")
            .with_member_of(["Group", "Role"])
            .with_attr("tenant_id", AttrSchema::required(AttrType::String))
            .with_attr(
                "allowed_visibilities",
                AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
            ),
    )
    .unwrap();

    reg.register_entity(EntityTypeSchema::new("Service").with_member_of(["Role"]))
        .unwrap();

    reg.register_entity(
        EntityTypeSchema::new("Record")
            .with_table("records")
            .with_column_mapping(ColumnMapping::new("id", "id", AttrType::Long, false))
            .with_column_mapping(ColumnMapping::new(
                "tenant_id",
                "tenant_id",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "owner_id",
                "owner_id",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "visibility",
                "visibility",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "amount",
                "amount",
                AttrType::Long,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "locked",
                "locked",
                AttrType::Bool,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "reviewer_tag",
                "reviewer_tag",
                AttrType::String,
                true,
            )),
    )
    .unwrap();

    for (name, read, write, sensitive) in [
        ("List", true, false, false),
        ("View", true, false, false),
        ("Update", false, true, false),
        ("Delete", false, true, true),
    ] {
        reg.register_action(ActionSchema {
            id: format!("Record::Action::\"{name}\""),
            namespace: "Record".to_owned(),
            name: name.to_owned(),
            principal_types: vec!["AdminUser".to_owned(), "Service".to_owned()],
            resource_types: vec!["Record".to_owned()],
            read,
            write,
            sensitive,
        })
        .unwrap();
    }

    reg
}

pub(super) fn record_column_mappings() -> Vec<ColumnMapping> {
    vec![
        ColumnMapping::new("id", "id", AttrType::Long, false),
        ColumnMapping::new("tenant_id", "tenant_id", AttrType::String, false),
        ColumnMapping::new("owner_id", "owner_id", AttrType::String, false),
        ColumnMapping::new("visibility", "visibility", AttrType::String, false),
        ColumnMapping::new("amount", "amount", AttrType::Long, false),
        ColumnMapping::new("locked", "locked", AttrType::Bool, false),
        ColumnMapping::new("reviewer_tag", "reviewer_tag", AttrType::String, true),
    ]
}
