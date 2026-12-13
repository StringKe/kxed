use std::collections::HashMap;
use std::sync::Arc;

use nsh_core::{
    AttributedText, Bounds, EventKind, ImageSource, InputConfig, MountBatch, MountItem, NodeId,
    Points, ResizeMode, ViewKind, ViewProps, ViewStyle, ROOT_ID,
};

mod html;
mod layout;
mod text;

#[cfg(test)]
mod tests;

pub(super) struct Document {
    nodes: HashMap<NodeId, Node>,
    order: HashMap<NodeId, usize>,
    rtl: bool,
    error: Option<String>,
}

struct Node {
    kind: ViewKind,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    frame: Option<Bounds<Points>>,
    style: Option<Box<ViewStyle>>,
    text: Option<Arc<AttributedText>>,
    props: Option<Box<ViewProps>>,
    input: Option<Box<InputConfig>>,
    input_content: Option<Bounds<Points>>,
    value: String,
    image: Option<(ImageSource, ResizeMode)>,
    press: bool,
    header: Option<NodeId>,
}

impl Node {
    fn new(kind: ViewKind) -> Self {
        Self {
            kind,
            parent: None,
            children: Vec::new(),
            frame: None,
            style: None,
            text: None,
            props: None,
            input: None,
            input_content: None,
            value: String::new(),
            image: None,
            press: false,
            header: None,
        }
    }

    fn key(&self) -> Option<&str> {
        self.props
            .as_ref()?
            .test_id
            .as_deref()
            .filter(|key| !key.is_empty())
    }

    fn boundary(&self) -> Option<&'static str> {
        if self.kind != ViewKind::View {
            return None;
        }
        let key = self.key()?;
        if key.starts_with("kx:server:") {
            Some("server")
        } else if key.starts_with("kx:client:") {
            Some("client")
        } else {
            None
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self {
            nodes: HashMap::from([(ROOT_ID, Node::new(ViewKind::View))]),
            order: HashMap::new(),
            rtl: false,
            error: None,
        }
    }
}

impl Document {
    pub(super) fn apply(&mut self, batch: MountBatch) {
        for item in batch.items {
            if self.error.is_some() {
                break;
            }
            if let Err(error) = self.update(item) {
                self.error = Some(error);
            }
        }
    }

    fn node(&mut self, id: NodeId) -> Result<&mut Node, String> {
        self.nodes
            .get_mut(&id)
            .ok_or_else(|| format!("nsh 挂载节点 {id} 不存在"))
    }

    fn detach(&mut self, id: NodeId) -> Result<(), String> {
        if id == ROOT_ID {
            return Err("nsh 根节点不能移动或删除".to_owned());
        }
        if let Some(parent) = self.node(id)?.parent.take() {
            self.node(parent)?.children.retain(|child| *child != id);
        }
        Ok(())
    }

    fn update(&mut self, item: MountItem) -> Result<(), String> {
        match item {
            MountItem::TreeOrder(ids) => {
                self.order.clear();
                self.order
                    .extend(ids.into_iter().enumerate().map(|(i, id)| (id, i)));
            }
            MountItem::Create { id, kind } => {
                if self.nodes.insert(id, Node::new(kind)).is_some() {
                    return Err(format!("nsh 挂载节点 {id} 重复创建"));
                }
            }
            MountItem::Insert {
                parent,
                child,
                before,
            } => {
                self.detach(child)?;
                let siblings = &mut self.node(parent)?.children;
                if let Some(index) = before.and_then(|id| siblings.iter().position(|n| *n == id)) {
                    siblings.insert(index, child);
                } else {
                    siblings.push(child);
                }
                self.node(child)?.parent = Some(parent);
            }
            MountItem::Remove { id } => self.detach(id)?,
            MountItem::Delete { id } => {
                self.detach(id)?;
                if let Some(node) = self.nodes.remove(&id) {
                    for child in node.children {
                        self.node(child)?.parent = None;
                    }
                }
                self.order.remove(&id);
            }
            MountItem::Frame { id, frame } => self.node(id)?.frame = Some(frame),
            MountItem::ViewStyle { id, style } => self.node(id)?.style = Some(style),
            MountItem::ViewProps { id, props } => self.node(id)?.props = Some(props),
            MountItem::AccessibilityLabel { id, label } => {
                self.node(id)?
                    .props
                    .get_or_insert_with(Default::default)
                    .accessibility
                    .label = label;
            }
            MountItem::Text { id, text, .. } => self.node(id)?.text = Some(text),
            MountItem::Input { id, config } => self.node(id)?.input = Some(config),
            MountItem::InputContent { id, content } => self.node(id)?.input_content = Some(content),
            MountItem::InputValue { id, text, .. } => self.node(id)?.value = text,
            MountItem::Image {
                id,
                source,
                resize_mode,
                ..
            } => {
                self.node(id)?.image = source.map(|src| (src, resize_mode));
            }
            MountItem::Events { id, events } => {
                self.node(id)?.press = events.contains(EventKind::Press);
            }
            MountItem::ScreenConfig { id, config } => self.node(id)?.header = config.header_view,
            MountItem::LayoutDirection { rtl } => self.rtl = rtl,
            _ => {}
        }
        Ok(())
    }

    fn children(&self, node: &Node) -> Vec<NodeId> {
        let mut ids = node.children.clone();
        if node.kind == ViewKind::Stack {
            return ids
                .into_iter()
                .rev()
                .find(|id| self.nodes[id].kind == ViewKind::Screen)
                .into_iter()
                .collect();
        }
        ids.retain(|id| !matches!(self.nodes[id].kind, ViewKind::HeaderItem | ViewKind::Modal));
        // Insert 受 zIndex 影响，文章阅读顺序取自逻辑树。
        if !self.order.is_empty() {
            ids.sort_by_key(|id| self.order.get(id).copied().unwrap_or(usize::MAX));
        }
        if let Some(header) = node.header.filter(|id| self.nodes.contains_key(id)) {
            ids.retain(|id| *id != header);
            ids.insert(0, header);
        }
        ids
    }

    pub(super) fn render(&self, assets: &serde_json::Value) -> Result<String, String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        html::render(self, assets)
    }
}
