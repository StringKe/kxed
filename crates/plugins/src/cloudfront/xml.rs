use super::error::{CloudFrontError, CloudFrontErrorKind};
use quick_xml::events::Event;
use quick_xml::Reader;

pub(super) const XMLNS: &str = "http://cloudfront.amazonaws.com/doc/2020-05-31/";

/// 响应 XML 的元素树；按元素名逐层取值，避免同名子元素（如 `Name`）在不同层级被混读。
#[derive(Debug, Default)]
pub(super) struct Node {
    pub(super) name: String,
    pub(super) text: String,
    pub(super) children: Vec<Node>,
}

impl Node {
    pub(super) fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub(super) fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |child| child.name == name)
    }

    pub(super) fn text_of(&self, name: &str) -> Option<String> {
        self.child(name).map(|child| child.text.trim().to_owned())
    }

    pub(super) fn bool_of(&self, name: &str) -> bool {
        self.text_of(name)
            .is_some_and(|text| text.eq_ignore_ascii_case("true"))
    }
}

pub(super) fn parse(xml: &str) -> Result<Node, CloudFrontError> {
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Node> = vec![Node::default()];
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => stack.push(Node {
                name: start.local_name().as_ref().to_owned(),
                ..Node::default()
            }),
            Ok(Event::Empty(empty)) => {
                let node = Node {
                    name: empty.local_name().as_ref().to_owned(),
                    ..Node::default()
                };
                push_child(&mut stack, node);
            }
            Ok(Event::End(_)) => {
                let node = stack.pop().ok_or_else(malformed)?;
                if stack.is_empty() {
                    return Err(malformed());
                }
                push_child(&mut stack, node);
            }
            Ok(Event::Text(text)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&text.xml10_content());
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                let resolved = match reference.resolve_char_ref() {
                    Ok(Some(ch)) => ch.to_string(),
                    Ok(None) => quick_xml::escape::resolve_predefined_entity(&reference)
                        .ok_or_else(malformed)?
                        .to_owned(),
                    Err(_) => return Err(malformed()),
                };
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&resolved);
                }
            }
            Ok(Event::CData(data)) => {
                let text = data.into_inner().into_owned();
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&text);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(malformed()),
        }
    }
    let mut root = stack.pop().ok_or_else(malformed)?;
    if !stack.is_empty() || root.children.len() != 1 {
        return Err(malformed());
    }
    Ok(root.children.remove(0))
}

fn push_child(stack: &mut [Node], node: Node) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    }
}

fn malformed() -> CloudFrontError {
    CloudFrontError::new(
        CloudFrontErrorKind::Failed,
        "CloudFront response is not well-formed XML",
    )
}

pub(super) fn escape(input: &str) -> String {
    quick_xml::escape::escape(input).into_owned()
}

/// 追加 `<tag>escaped</tag>`。
pub(super) fn element(out: &mut String, tag: &str, value: &str) {
    out.push('<');
    out.push_str(tag);
    out.push('>');
    out.push_str(&escape(value));
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}
