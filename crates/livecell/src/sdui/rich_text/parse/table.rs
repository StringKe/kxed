//! 表格：行数、列数封顶，每行格子数相同，格子里只有段落。合并格子与列宽没有对应的属性，带上就按表外的键拒绝。

use super::{Kind, Object, Parsed, Parser, NODE_KEYS};
use crate::sdui::rich_text::node::{Block, Cell};
use serde_json::Value;

const MAX_ROWS: usize = 50;
const MAX_COLUMNS: usize = 10;

impl Parser<'_> {
    pub(super) fn table(&mut self, node: &Object, depth: usize) -> Parsed<Block> {
        self.attrs(node, &[])?;
        let mut columns = None;
        let rows = self.children(node, depth + 1, |parser, row, depth| {
            let cells = parser.row(row, depth)?;
            if cells.len() == *columns.get_or_insert(cells.len()) {
                Ok(cells)
            } else {
                Err(parser.fail_in("content", Kind::InvalidContent))
            }
        })?;
        self.sized(rows, MAX_ROWS).map(Block::Table)
    }

    fn row(&mut self, value: &Value, depth: usize) -> Parsed<Vec<Cell>> {
        let (node, kind) = self.open(value, depth)?;
        if kind != "tableRow" {
            return Err(self.fail(Kind::InvalidContent));
        }
        self.keys(node, NODE_KEYS)?;
        self.attrs(node, &[])?;
        let cells = self.children(node, depth + 1, Self::cell)?;
        self.sized(cells, MAX_COLUMNS)
    }

    fn cell(&mut self, value: &Value, depth: usize) -> Parsed<Cell> {
        let (node, kind) = self.open(value, depth)?;
        if !matches!(kind, "tableHeader" | "tableCell") {
            return Err(self.fail(Kind::InvalidContent));
        }
        self.keys(node, NODE_KEYS)?;
        self.attrs(node, &[])?;
        let content = self.children(node, depth + 1, |parser, value, depth| {
            let (_, kind) = parser.open(value, depth)?;
            if kind == "paragraph" {
                parser.block(value, depth)
            } else {
                Err(parser.fail(Kind::InvalidContent))
            }
        })?;
        Ok(Cell {
            header: kind == "tableHeader",
            content: self.filled(content)?,
        })
    }

    fn sized<T>(&self, items: Vec<T>, max: usize) -> Parsed<Vec<T>> {
        if items.len() > max {
            Err(self.fail_in("content", Kind::InvalidContent))
        } else {
            self.filled(items)
        }
    }
}
