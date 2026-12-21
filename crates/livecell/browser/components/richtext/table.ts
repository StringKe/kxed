import { Node as NodeExtension, type ChainedCommands, type CommandProps, type Editor } from '@tiptap/core'
import { Fragment, Slice, type Node, type NodeType, type Schema } from '@tiptap/pm/model'
import { Plugin, TextSelection, type EditorState } from '@tiptap/pm/state'
import { isInTable, selectedRect, TableMap } from '@tiptap/pm/tables'
import { Table, TableCell, TableHeader, TableRow } from '@tiptap/extension-table'
import type { Flags } from './tools'

// 与服务端的上限一致。
const MAX_ROWS = 50
const MAX_COLUMNS = 10

export function withinLimits(table: Node): boolean {
  return table.childCount <= MAX_ROWS && table.children.every((row) => row.childCount <= MAX_COLUMNS)
}

// 整表的上限：粘贴格子会把表格撑大，Tab 会在末尾加行，都在这里拦。
function limited(doc: Node): boolean {
  return doc.children.every((node) => node.type.name !== 'table' || withinLimits(node))
}

// 文档里只有文字块的内容，取成一串段落；放不进格子的列表、标题与引用保住文字，图片丢掉。
function paragraphs(content: Fragment, schema: Schema): Node[] {
  const { paragraph } = schema.nodes
  const result: Node[] = []
  content.descendants((node) => {
    if (!node.isTextblock) return true
    if (node.type.spec.code) result.push(...node.textContent.split('\n').map((line) => paragraph.create(null, line ? schema.text(line) : null)))
    else if (node.content.size > 0) result.push(paragraph.create(node.attrs, node.content))
    return false
  })
  return result
}

// 合并格子拆成单格：内容留在左上角那格，其余补空。超出上限的表格放不进文档，只留文字。
function regular(table: Node): Node[] {
  const { schema } = table.type
  const { map, width, height } = TableMap.get(table)
  if (width === 0 || width > MAX_COLUMNS || height > MAX_ROWS) return paragraphs(table.content, schema)
  const placed = new Set<number>()
  const cellAt = (pos: number) => {
    // 位置 0 是行首而不是格子，表示这里缺一格。
    const cell = pos > 0 ? table.nodeAt(pos) : null
    const content = cell && !placed.has(pos) ? cell.content : null
    placed.add(pos)
    return (cell?.type ?? schema.nodes.tableCell).createAndFill(null, content)!
  }
  const rows = Array.from({ length: height }, (_, row) => schema.nodes.tableRow.create(null, map.slice(row * width, (row + 1) * width).map(cellAt)))
  return [table.type.create(null, rows)]
}

// 粘贴与拖入的内容在落进文档之前整理成服务端收得下的形状。
export function tidyPaste(slice: Slice, state: EditorState): Slice {
  const { schema } = state
  const { table, tableRow, paragraph } = schema.nodes
  // 从格子选区复制出来的是一串行，没有外面的表格。
  const rows = slice.content.firstChild?.type === tableRow
  const source = rows ? [table.create(null, slice.content)] : slice.content.content
  let nodes = source.flatMap((node) => (node.type === table ? regular(node) : [node]))
  const isTable = nodes.length === 1 && nodes[0].type === table
  if (isInTable(state) && !isTable && nodes.some((node) => node.isBlock && node.type !== paragraph)) nodes = paragraphs(Fragment.from(nodes), schema)
  const content = Fragment.from(nodes)
  // 改过形状之后原来的开口深度可能已经不存在。
  const open = Slice.maxOpen(content)
  return new Slice(content, rows ? 0 : Math.min(slice.openStart, open.openStart), rows ? 0 : Math.min(slice.openEnd, open.openEnd))
}

const inCell = (element: HTMLElement) => !!element.parentElement?.closest('td, th')

function span(limit: number) {
  return {
    default: 1,
    rendered: false,
    // 只在粘贴时短暂存在，tidyPaste 随后拆开；多留一格，超限的表格才认得出来。
    parseHTML: (element: HTMLElement, name: string) => Math.min(Math.max(Number.parseInt(element.getAttribute(name) ?? '', 10) || 1, 1), limit + 1),
  }
}

// colspan、rowspan 与 colwidth 是 prosemirror-tables 计算格子位置要读的属性，不进取值：doc.ts 的规范化没有登记它们。
const cell = {
  content: 'paragraph+',
  addAttributes() {
    const colspan = span(MAX_COLUMNS)
    const rowspan = span(MAX_ROWS)
    return {
      colspan: { ...colspan, parseHTML: (element: HTMLElement) => colspan.parseHTML(element, 'colspan') },
      rowspan: { ...rowspan, parseHTML: (element: HTMLElement) => rowspan.parseHTML(element, 'rowspan') },
      colwidth: { default: null, rendered: false, parseHTML: () => null },
    }
  },
}

const BLOCKS = 'ul, ol, li, h1, h2, h3, h4, h5, h6, blockquote, pre, p, div, table, thead, tbody, tfoot, tr, td, th'

const table = Table.extend({
  // 不进 block 组，列表、引用与格子里就都放不下它。
  group: '',
  parseHTML() {
    return [
      { tag: 'table', getAttrs: (element) => (inCell(element) ? false : null) },
      // 格子里只有段落。解析器遇到放不下的块会把外层表格拆断，所以格子里的块只取文字，图片不要；判断看粘贴内容自己的结构，光标在不在表格里不影响。
      { tag: 'img', priority: 70, ignore: true, getAttrs: (element) => (inCell(element) ? null : false) },
      { tag: 'td, th', node: 'paragraph', priority: 65, getAttrs: (element) => (inCell(element) && !element.querySelector(BLOCKS) ? null : false) },
      { tag: 'ul, ol, li, h1, h2, h3, h4, h5, h6, blockquote, pre, table, thead, tbody, tfoot, tr, td, th', priority: 60, skip: true, getAttrs: (element) => (inCell(element) ? null : false) },
    ]
  },
  // 横向滚动落在外层 div 上；列宽由内容决定，不写 colgroup 与内联宽度。
  renderHTML: () => ['div', { 'data-kxed-table': '' }, ['table', ['tbody', 0]]],
  addProseMirrorPlugins() {
    return [
      ...(this.parent?.() ?? []),
      new Plugin({
        filterTransaction: (transaction) => !transaction.docChanged || limited(transaction.doc),
        props: { transformPasted: (slice, view) => tidyPaste(slice, view.state) },
      }),
    ]
  },
}).configure({ resizable: false, View: null })

export const tableExtensions = [NodeExtension.create({ name: 'doc', topNode: true, content: '(block | table)+' }), table, TableRow.extend({ content: '(tableCell | tableHeader)+' }), TableCell.extend(cell), TableHeader.extend(cell)]

// 3×3、首行为表头，光标进第一格。空段落直接换成表格，其余情况插在光标所在的块之后，不拆段也不删选中的内容。
export function insertTable({ state, tr, dispatch }: CommandProps): boolean {
  const { $from, $to } = tr.selection
  // 表格只能在最外层。
  if ($from.depth > 1 || $to.depth > 1) return false
  if (!dispatch) return true
  const { nodes } = state.schema
  const row = (type: NodeType) =>
    nodes.tableRow.create(
      null,
      [type, type, type].map((cellType) => cellType.createAndFill()!),
    )
  const inserted = nodes.table.create(null, [row(nodes.tableHeader), row(nodes.tableCell), row(nodes.tableCell)])
  const replaces = $to.parent.type === nodes.paragraph && $to.parent.content.size === 0
  const end = $to.depth > 0 ? $to.after(1) : $to.pos
  const start = replaces ? $to.before(1) : end
  // 表格落在文末时补一段，后面才有地方接着写。
  tr.replaceWith(start, end, end === tr.doc.content.size ? [inserted, nodes.paragraph.create()] : inserted)
  tr.setSelection(TextSelection.near(tr.doc.resolve(start + 1))).scrollIntoView()
  return true
}

const EDITS: Partial<Record<string, (chain: ChainedCommands) => ChainedCommands>> = {
  rowAbove: (chain) => chain.addRowBefore(),
  rowBelow: (chain) => chain.addRowAfter(),
  deleteRow: (chain) => chain.deleteRow(),
  columnBefore: (chain) => chain.addColumnBefore(),
  columnAfter: (chain) => chain.addColumnAfter(),
  deleteColumn: (chain) => chain.deleteColumn(),
  toggleHeader: (chain) => chain.toggleHeaderRow(),
  deleteTable: (chain) => chain.deleteTable(),
}

// 按钮说的左右是看到的左右；表格按自己的文字方向排列，从右到左时左边是后一列。
function visual(editor: Editor, edit: string): string {
  if (edit !== 'columnLeft' && edit !== 'columnRight') return edit
  const dom = editor.view.nodeDOM(selectedRect(editor.state).tableStart - 1)
  const rtl = dom instanceof HTMLElement && getComputedStyle(dom).direction === 'rtl'
  return (edit === 'columnLeft') === rtl ? 'columnAfter' : 'columnBefore'
}

export function runTableEdit(editor: Editor, edit: string) {
  if (editor.isEditable && isInTable(editor.state)) EDITS[visual(editor, edit)]?.(editor.chain().focus()).run()
}

// 光标不在表格里时返回 null，否则是面板各按钮的禁用状态。删到只剩一行或一列时用「删除表格」。
export function tableLimits(state: EditorState): Flags | null {
  if (!isInTable(state)) return null
  const { map, top, bottom, left, right } = selectedRect(state)
  return {
    addRow: map.height >= MAX_ROWS,
    addColumn: map.width >= MAX_COLUMNS,
    deleteRow: top === 0 && bottom === map.height,
    deleteColumn: left === 0 && right === map.width,
  }
}
