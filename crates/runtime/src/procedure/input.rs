use serde::de::{DeserializeOwned, Error as _};
use serde::ser::{Error as _, SerializeMap};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use utoipa::openapi::schema::{AllOfBuilder, ObjectBuilder, Schema};
use utoipa::openapi::RefOr;
use utoipa::{PartialSchema, ToSchema};

/// 只带 `Found<E>` 参数的 procedure 的 input：线上是 `{ "id": .. }`，Rust 调用写 `Id::new(7)`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Id<K>(pub K);

impl<K> Id<K> {
    pub fn new(id: K) -> Self {
        Self(id)
    }

    pub fn into_inner(self) -> K {
        self.0
    }
}

/// 带 `Found<E>` 又带 input 的 procedure 的 input：线上 `id` 与 `I` 的字段平铺在同一个对象里。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithId<K, I> {
    pub id: K,
    pub input: I,
}

impl<K, I> WithId<K, I> {
    pub fn new(id: K, input: I) -> Self {
        Self { id, input }
    }

    pub fn into_parts(self) -> (K, I) {
        (self.id, self.input)
    }
}

impl<K: Serialize> Serialize for Id<K> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("id", &self.0)?;
        map.end()
    }
}

impl<'de, K: DeserializeOwned> Deserialize<'de> for Id<K> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (id, rest) = split_id(Value::deserialize(deserializer)?).map_err(D::Error::custom)?;
        if let Some(field) = rest.keys().next() {
            return Err(D::Error::unknown_field(field, &["id"]));
        }
        Ok(Self(id))
    }
}

impl<K: Serialize, I: Serialize> Serialize for WithId<K, I> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = match serde_json::to_value(&self.input).map_err(S::Error::custom)? {
            Value::Object(fields) => fields,
            Value::Null => Map::new(),
            _ => return Err(S::Error::custom("the input next to `id` must be an object")),
        };
        let id = serde_json::to_value(&self.id).map_err(S::Error::custom)?;
        fields.insert("id".to_owned(), id);
        fields.serialize(serializer)
    }
}

impl<'de, K: DeserializeOwned, I: DeserializeOwned> Deserialize<'de> for WithId<K, I> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (id, rest) = split_id(Value::deserialize(deserializer)?).map_err(D::Error::custom)?;
        let input = I::deserialize(Value::Object(rest)).map_err(D::Error::custom)?;
        Ok(Self { id, input })
    }
}

/// 先取出 `id` 再把其余字段交给 `I`，不用 `serde(flatten)`：flatten 与 `deny_unknown_fields` 冲突。
fn split_id<K: DeserializeOwned>(value: Value) -> Result<(K, Map<String, Value>), String> {
    let Value::Object(mut fields) = value else {
        return Err("expected an object with an `id` field".to_owned());
    };
    let id = fields
        .remove("id")
        .ok_or_else(|| "missing field `id`".to_owned())?;
    let id = K::deserialize(id).map_err(|error| format!("invalid `id`: {error}"))?;
    Ok((id, fields))
}

impl<K> garde::Validate for Id<K> {
    type Context = ();

    fn validate_into(
        &self,
        _: &Self::Context,
        _: &mut dyn FnMut() -> garde::Path,
        _: &mut garde::Report,
    ) {
    }
}

impl<K, I: garde::Validate<Context = ()>> garde::Validate for WithId<K, I> {
    type Context = ();

    fn validate_into(
        &self,
        context: &Self::Context,
        parent: &mut dyn FnMut() -> garde::Path,
        report: &mut garde::Report,
    ) {
        self.input.validate_into(context, parent, report);
    }
}

fn id_object<K: PartialSchema>() -> Schema {
    ObjectBuilder::new()
        .property("id", K::schema())
        .required("id")
        .into()
}

impl<K: PartialSchema> PartialSchema for Id<K> {
    fn schema() -> RefOr<Schema> {
        id_object::<K>().into()
    }
}

impl<K: PartialSchema> ToSchema for Id<K> {}

impl<K: PartialSchema, I: ToSchema> PartialSchema for WithId<K, I> {
    fn schema() -> RefOr<Schema> {
        Schema::AllOf(
            AllOfBuilder::new()
                .item(id_object::<K>())
                .item(I::schema())
                .build(),
        )
        .into()
    }
}

impl<K: PartialSchema, I: ToSchema> ToSchema for WithId<K, I> {
    fn schemas(schemas: &mut Vec<(String, RefOr<Schema>)>) {
        I::schemas(schemas);
    }
}
