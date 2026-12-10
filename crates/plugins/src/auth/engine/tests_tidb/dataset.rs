use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AttrValue, ColumnMapping, EntityTypeSchema, EntityUid,
    SchemaRegistry,
};
use std::collections::BTreeMap;

pub(super) fn build_parity_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();

    // 显式声明 Group 支持多级继承（Group in Group）
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["Group"]))
        .unwrap();
    reg.register_entity(EntityTypeSchema::new("Role")).unwrap();

    reg.register_entity(
        EntityTypeSchema::new("AdminUser")
            .with_member_of(["Group", "Role"])
            .with_attr("tenant_id", AttrSchema::required(AttrType::String))
            .with_attr(
                "allowed_scopes",
                AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
            )
            .with_attr(
                "allowed_regions",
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
                "owner",
                "owner_id",
                AttrType::Entity("AdminUser".to_owned()),
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "scope",
                "scope",
                AttrType::String,
                false,
            ))
            .with_column_mapping(ColumnMapping::new(
                "region",
                "region",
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
            ))
            .with_column_mapping(ColumnMapping::new(
                "audit_level",
                "audit_level",
                AttrType::Long,
                true,
            ))
            // 仅在 Schema 声明、故意不加入 ColumnMapping，用于验证未映射属性拒译
            .with_attr("unmapped_note", AttrSchema::optional(AttrType::String)),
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

pub(super) fn parity_column_mappings() -> Vec<ColumnMapping> {
    vec![
        ColumnMapping::new("id", "id", AttrType::Long, false),
        ColumnMapping::new("tenant_id", "tenant_id", AttrType::String, false),
        ColumnMapping::new(
            "owner",
            "owner_id",
            AttrType::Entity("AdminUser".to_owned()),
            false,
        ),
        ColumnMapping::new("scope", "scope", AttrType::String, false),
        ColumnMapping::new("region", "region", AttrType::String, false),
        ColumnMapping::new("amount", "amount", AttrType::Long, false),
        ColumnMapping::new("locked", "locked", AttrType::Bool, false),
        ColumnMapping::new("reviewer_tag", "reviewer_tag", AttrType::String, true),
        ColumnMapping::new("audit_level", "audit_level", AttrType::Long, true),
    ]
}

pub(super) struct ParityRow {
    pub(super) id: i64,
    pub(super) tenant_id: &'static str,
    pub(super) owner_id: &'static str,
    pub(super) scope: &'static str,
    pub(super) region: &'static str,
    pub(super) amount: i64,
    pub(super) locked: bool,
    pub(super) reviewer_tag: Option<&'static str>,
    pub(super) audit_level: Option<i64>,
}

impl ParityRow {
    pub(super) fn to_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut m = BTreeMap::new();
        m.insert("id".to_owned(), AttrValue::Int(self.id));
        m.insert(
            "tenant_id".to_owned(),
            AttrValue::String(self.tenant_id.to_owned()),
        );
        m.insert(
            "owner".to_owned(),
            AttrValue::Entity(EntityUid::new("AdminUser", self.owner_id).unwrap()),
        );
        m.insert("scope".to_owned(), AttrValue::String(self.scope.to_owned()));
        m.insert(
            "region".to_owned(),
            AttrValue::String(self.region.to_owned()),
        );
        m.insert("amount".to_owned(), AttrValue::Int(self.amount));
        m.insert("locked".to_owned(), AttrValue::Bool(self.locked));
        if let Some(tag) = self.reviewer_tag {
            m.insert("reviewer_tag".to_owned(), AttrValue::String(tag.to_owned()));
        }
        if let Some(level) = self.audit_level {
            m.insert("audit_level".to_owned(), AttrValue::Int(level));
        }
        m
    }
}

#[allow(clippy::too_many_arguments)]
fn row(
    id: i64,
    tenant_id: &'static str,
    owner_id: &'static str,
    scope: &'static str,
    region: &'static str,
    amount: i64,
    locked: bool,
    reviewer_tag: Option<&'static str>,
    audit_level: Option<i64>,
) -> ParityRow {
    ParityRow {
        id,
        tenant_id,
        owner_id,
        scope,
        region,
        amount,
        locked,
        reviewer_tag,
        audit_level,
    }
}

pub(super) fn parity_dataset() -> Vec<ParityRow> {
    vec![
        // 1-4: t1 基础匹配与边界（NULL reviewer_tag / audit_level、金额上下界）
        row(1, "t1", "alice", "public", "us", 0, false, None, None),
        row(
            2,
            "t1",
            "alice",
            "internal",
            "eu",
            500,
            false,
            Some("ok"),
            Some(3),
        ),
        row(3, "t1", "alice", "secret", "us", 100, false, None, Some(5)),
        row(
            4,
            "t1",
            "alice",
            "public",
            "us",
            501,
            false,
            Some("vip"),
            Some(4),
        ),
        // 5-7: forbid 命中（locked = true / reviewer_tag = "classified" / "blocked"）
        row(5, "t1", "alice", "public", "us", 50, true, None, Some(5)),
        row(
            6,
            "t1",
            "alice",
            "public",
            "us",
            50,
            false,
            Some("classified"),
            Some(5),
        ),
        row(
            7,
            "t1",
            "frank",
            "public",
            "us",
            50,
            false,
            Some("blocked"),
            Some(1),
        ),
        // 8-10: 跨租户、多组、owner == principal
        row(8, "t2", "bob", "public", "us", 100, false, None, None),
        row(9, "t1", "eve", "secret", "ap", 999, false, None, Some(1)),
        row(
            10,
            "t1",
            "carol",
            "public",
            "ap",
            200,
            false,
            Some("ok"),
            Some(2),
        ),
        // 11-14: 整型边界（i64::MIN / -1 / i64::MAX，含可空 audit_level 负数与极值）
        row(
            11,
            "t1",
            "frank",
            "public",
            "us",
            i64::MIN,
            false,
            None,
            Some(i64::MIN),
        ),
        row(
            12,
            "t1",
            "frank",
            "public",
            "us",
            -1,
            false,
            Some("ok"),
            Some(-1),
        ),
        row(
            13,
            "t1",
            "dave",
            "public",
            "us",
            i64::MAX,
            false,
            Some("vip"),
            Some(i64::MAX),
        ),
        row(
            14,
            "t1",
            "frank",
            "internal",
            "us",
            42,
            false,
            Some("other"),
            Some(0),
        ),
        // 15-19: 大小写敏感边界（MySQL/TiDB 默认 collation 校验）
        row(15, "T1", "alice", "public", "us", 100, false, None, Some(3)),
        row(16, "t1", "alice", "Public", "us", 100, false, None, Some(3)),
        row(17, "t1", "alice", "public", "US", 100, false, None, Some(3)),
        row(18, "t1", "Eve", "secret", "ap", 100, false, None, Some(1)),
        // reviewer_tag = "Classified"（首字母大写）不应命中 forbid `== "classified"`
        row(
            19,
            "t1",
            "alice",
            "public",
            "us",
            100,
            false,
            Some("Classified"),
            None,
        ),
        // 20: locked = true 且 owner == eve，验证显式 forbid 覆盖 owner permit
        row(20, "t1", "eve", "public", "us", 10, true, None, None),
    ]
}
