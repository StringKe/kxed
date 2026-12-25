//! 规范化 schema 到 PHP 声明：对象是带 `fromArray`、`toArray` 的 final class，字符串 enum 是 backed enum，内部标签 enum 是抽象类加各分支子类。内联对象按所在位置起名提升；标量与无标签联合的命名类型在引用处内联。
//! 全部成员都是对象的 `allOf`（`WithId`）合并成一个 class，字段是 `id` 加表单字段。

use crate::rpc::codegen::php::names::{
    case_name, class_problem, doc_block, literal, member, one_line, pascal,
};
use crate::rpc::codegen::php::shape::{Shape, field_read};
use kxed_runtime::procedure::description::{
    Variant, merge_all_of, ref_name, split_nullable, string_enum, tagged_union,
};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub struct Types<'a> {
    named: &'a BTreeMap<String, Value>,
    client: &'a str,
    /// 已产出的声明，键是类名；分支子类登记成空串，只用于同名检查。
    pub declarations: BTreeMap<String, String>,
}

impl<'a> Types<'a> {
    pub fn new(named: &'a BTreeMap<String, Value>, client: &'a str) -> Self {
        Self {
            named,
            client,
            declarations: BTreeMap::new(),
        }
    }

    pub fn declare_named(&mut self) -> Result<(), String> {
        for (name, schema) in self.named {
            if declarable(schema) {
                self.declare(name, schema)?;
            }
        }
        Ok(())
    }

    /// `context` 是内联对象被提升时的类名。
    pub fn shape(&mut self, schema: &Value, context: &str) -> Result<Shape, String> {
        let (schema, nullable) = split_nullable(schema);
        let shape = self.plain(&schema, context)?;
        Ok(if nullable { shape.nullable() } else { shape })
    }

    fn plain(&mut self, schema: &Value, context: &str) -> Result<Shape, String> {
        if let Some(name) = ref_name(schema) {
            let target = self
                .named
                .get(name)
                .ok_or_else(|| format!("type `{name}` is referenced but not described"))?;
            if declarable(target) {
                return Ok(class_shape(name, target));
            }
            return self.shape(&target.clone(), name);
        }
        let merged = merge_all_of(schema, self.named);
        let schema = merged.as_ref().unwrap_or(schema);
        if declarable(schema) {
            self.declare(context, schema)?;
            return Ok(class_shape(context, schema));
        }
        let Some(Value::String(kind)) = schema.get("type") else {
            return Ok(Shape::Mixed);
        };
        Ok(match kind.as_str() {
            "string" => Shape::Scalar("string"),
            "boolean" => Shape::Scalar("bool"),
            "number" => Shape::Scalar("float"),
            "integer" => Shape::Scalar("int"),
            "array" => {
                let item = schema.get("items").cloned().unwrap_or(Value::Null);
                Shape::List(Box::new(self.shape(&item, &format!("{context}Item"))?))
            }
            "object" => match schema.get("additionalProperties") {
                Some(Value::Object(value)) => Shape::Map(Box::new(
                    self.shape(&Value::Object(value.clone()), &format!("{context}Value"))?,
                )),
                _ => Shape::Map(Box::new(Shape::Mixed)),
            },
            _ => Shape::Mixed,
        })
    }

    fn claim(&mut self, name: &str) -> Result<bool, String> {
        if let Some(problem) = class_problem(name, self.client) {
            return Err(problem);
        }
        if self.declarations.contains_key(name) {
            return if self.named.contains_key(name) {
                Ok(false)
            } else {
                Err(format!(
                    "two inline types are both named `{name}`; give one of them a named type"
                ))
            };
        }
        if let Some(other) = self
            .declarations
            .keys()
            .find(|other| other.eq_ignore_ascii_case(name))
        {
            return Err(format!(
                "types `{other}` and `{name}` differ only in case, which PHP class names ignore; rename one with #[schema(as = ..)]"
            ));
        }
        self.declarations.insert(name.to_owned(), String::new());
        Ok(true)
    }

    fn declare(&mut self, name: &str, schema: &Value) -> Result<(), String> {
        if !self.claim(name)? {
            return Ok(());
        }
        let description = text_of(schema);
        let text = if let Some((tag, variants)) = tagged_union(schema) {
            self.union(name, &description, &tag, &variants)?
        } else if let Some(values) = string_enum(schema) {
            enumeration(name, &description, &values)
        } else {
            let entries = schema.as_object().cloned().unwrap_or_default();
            self.class(name, &description, "", &entries, None)?
        };
        self.declarations.insert(name.to_owned(), text);
        Ok(())
    }

    fn union(
        &mut self,
        name: &str,
        description: &str,
        tag: &str,
        variants: &[Variant],
    ) -> Result<String, String> {
        let mut arms = Vec::new();
        let mut classes = Vec::new();
        for (value, schema) in variants {
            let class = format!("{name}{}", pascal(value));
            self.claim(&class)?;
            arms.push(format!(
                "            {} => {class}::fromArray($data),",
                literal(value)
            ));
            let text = text_of(&Value::Object(schema.clone()));
            classes.push(self.class(
                &class,
                &text,
                &format!(" extends {name}"),
                schema,
                Some((tag, value)),
            )?);
        }
        let read = field_read(tag, true);
        let unknown_prefix = literal(&format!("unknown {tag}: "));
        Ok(format!(
            "{}abstract class {name}\n{{\n    /** @param array<string, mixed> $data */\n    public static function fromArray(array $data): self\n    {{\n        return match ({read}) {{\n{}\n            default => throw new \\UnexpectedValueException({unknown_prefix} . json_encode({read})),\n        }};\n    }}\n\n    /** @return array<string, mixed> */\n    abstract public function toArray(): array;\n}}\n\n{}",
            doc_block(description, ""),
            arms.join("\n"),
            classes.join("\n")
        ))
    }

    /// `tag` 是标签联合的分支：标签字段不进构造参数，`toArray` 里写回固定值。
    fn class(
        &mut self,
        name: &str,
        description: &str,
        extends: &str,
        schema: &Map<String, Value>,
        tag: Option<(&str, &str)>,
    ) -> Result<String, String> {
        let required: Vec<&str> = schema
            .get("required")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let empty = Map::new();
        let properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let mut fields = Vec::new();
        for (field, property) in properties
            .iter()
            .filter(|(field, _)| Some(field.as_str()) != tag.map(|(key, _)| key))
        {
            let optional = !required.contains(&field.as_str());
            let shape = self.shape(property, &format!("{name}{}", pascal(field)))?;
            let shape = if optional { shape.nullable() } else { shape };
            fields.push((
                field.as_str(),
                member(field),
                shape,
                optional,
                text_of(property),
            ));
        }
        fields.sort_by_key(|(_, _, shape, _, _)| shape.is_nullable());
        let mut out = format!(
            "{}final class {name}{extends}\n{{\n",
            doc_block(description, "")
        );
        if !fields.is_empty() {
            let params: Vec<String> = fields
                .iter()
                .map(|(_, member, shape, _, text)| {
                    let doc = match (shape.needs_doc(), text.is_empty()) {
                        (true, true) => format!("        /** @var {} */\n", shape.doc()),
                        (true, false) => {
                            format!("        /** @var {} {} */\n", shape.doc(), one_line(text))
                        }
                        (false, false) => doc_block(text, "        "),
                        (false, true) => String::new(),
                    };
                    let default = if shape.is_nullable() { " = null" } else { "" };
                    format!(
                        "{doc}        public readonly {} ${member}{default},",
                        shape.native()
                    )
                })
                .collect();
            out.push_str(&format!(
                "    public function __construct(\n{}\n    ) {{\n    }}\n\n",
                params.join("\n")
            ));
        }
        let reads: Vec<String> = fields
            .iter()
            .map(|(field, member, shape, optional, _)| {
                format!(
                    "            {member}: {},",
                    shape.decode(&field_read(field, *optional || shape.is_nullable()))
                )
            })
            .collect();
        let build = if reads.is_empty() {
            "new self()".to_owned()
        } else {
            format!("new self(\n{}\n        )", reads.join("\n"))
        };
        out.push_str(&format!("    /** @param array<string, mixed> $data */\n    public static function fromArray(array $data): self\n    {{\n        return {build};\n    }}\n\n"));
        let mut writes: Vec<String> = tag
            .map(|(key, value)| format!("            {} => {},", literal(key), literal(value)))
            .into_iter()
            .collect();
        writes.extend(fields.iter().map(|(field, member, shape, _, _)| {
            format!(
                "            {} => {},",
                literal(field),
                shape.encode(&format!("$this->{member}"))
            )
        }));
        let body = if writes.is_empty() {
            "[]".to_owned()
        } else {
            format!("[\n{}\n        ]", writes.join("\n"))
        };
        out.push_str(&format!("    /** @return array<string, mixed> */\n    public function toArray(): array\n    {{\n        return {body};\n    }}\n}}\n"));
        Ok(out)
    }
}

fn class_shape(name: &str, schema: &Value) -> Shape {
    let (schema, _) = split_nullable(schema);
    if tagged_union(&schema).is_none() && string_enum(&schema).is_some() {
        Shape::Enum(name.to_owned())
    } else {
        Shape::Object(name.to_owned())
    }
}

fn declarable(schema: &Value) -> bool {
    let (schema, _) = split_nullable(schema);
    ref_name(&schema).is_none()
        && (tagged_union(&schema).is_some()
            || string_enum(&schema).is_some()
            || schema
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|properties| !properties.is_empty()))
}

fn text_of(schema: &Value) -> String {
    schema
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn enumeration(name: &str, description: &str, values: &[String]) -> String {
    let cases: Vec<String> = values
        .iter()
        .map(|value| format!("    case {} = {};", case_name(value), literal(value)))
        .collect();
    format!(
        "{}enum {name}: string\n{{\n{}\n}}\n",
        doc_block(description, ""),
        cases.join("\n")
    )
}
