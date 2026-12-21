import type { ChainedCommands, Editor } from '@tiptap/core'
import { ALIGNMENTS, clearFormat, currentLayout, currentStyle, setLayout, setStyle, STYLES, toggleAlignment } from './style'
import { insertTable } from './table'

export type Flags = Record<string, boolean>
export type Choices = Record<string, string>

interface Tool {
  // value 是下拉选中的取值，空串是「默认」或「正文」。
  run(chain: ChainedCommands, value: string): ChainedCommands
  active?(editor: Editor): boolean
  // 执行后当前位置会加深几层；取消同一种格式时不加深。
  deepens?(editor: Editor): number
}

const HEADINGS: Partial<Record<string, 2 | 3>> = { heading2: 2, heading3: 3 }

function listDepth(editor: Editor): number {
  const { $from } = editor.state.selection
  return $from.depth > 0 && $from.node(-1).type.name === 'listItem' ? 0 : 2
}

// link 与 image 不在表里：它们先打开面板或选文件，不直接改文档。block 是「正文与标题」下拉，取值是标题工具名。
export const TOOLS: Partial<Record<string, Tool>> = {
  block: {
    run(chain, value) {
      const level = HEADINGS[value]
      return level ? chain.setHeading({ level }) : chain.setParagraph()
    },
  },
  bold: { run: (chain) => chain.toggleBold(), active: (editor) => editor.isActive('bold') },
  italic: { run: (chain) => chain.toggleItalic(), active: (editor) => editor.isActive('italic') },
  underline: { run: (chain) => chain.toggleUnderline(), active: (editor) => editor.isActive('underline') },
  strike: { run: (chain) => chain.toggleStrike(), active: (editor) => editor.isActive('strike') },
  ...Object.fromEntries(Object.entries(STYLES).map(([name, { attribute }]): [string, Tool] => [name, { run: (chain, value) => chain.command(setStyle(attribute, value || null)), active: (editor) => !!currentStyle(editor.state)[attribute] }])),
  lineHeight: { run: (chain, value) => chain.command(setLayout('lineHeight', value || null)), active: (editor) => !!currentLayout(editor.state, 'lineHeight') },
  clearFormat: { run: (chain) => chain.command(clearFormat) },
  ...Object.fromEntries(Object.entries(ALIGNMENTS).map(([name, value]): [string, Tool] => [name, { run: (chain) => chain.command(toggleAlignment(value)), active: (editor) => currentLayout(editor.state, 'textAlign') === value }])),
  quote: { run: (chain) => chain.toggleBlockquote(), active: (editor) => editor.isActive('blockquote'), deepens: (editor) => (editor.isActive('blockquote') ? 0 : 1) },
  code: { run: (chain) => chain.toggleCodeBlock(), active: (editor) => editor.isActive('codeBlock') },
  bullet: { run: (chain) => chain.toggleBulletList(), active: (editor) => editor.isActive('bulletList'), deepens: listDepth },
  number: { run: (chain) => chain.toggleOrderedList(), active: (editor) => editor.isActive('orderedList'), deepens: listDepth },
  outdent: { run: (chain) => chain.liftListItem('listItem') },
  indent: { run: (chain) => chain.sinkListItem('listItem'), deepens: () => 2 },
  table: { run: (chain) => chain.command(insertTable) },
  undo: { run: (chain) => chain.undo() },
  redo: { run: (chain) => chain.redo() },
}

// 服务端以 doc 为第 1 层、文字也算一层；$from.depth 以 doc 为 0，所以光标处的文字在 depth + 2 层。
function tooDeep(editor: Editor, tool: Tool, maxDepth: number): boolean {
  const { $from, $to } = editor.state.selection
  const added = tool.deepens?.(editor) ?? 0
  return added > 0 && Math.max($from.depth, $to.depth) + 2 + added > maxDepth
}

function usable(editor: Editor, name: string, maxDepth: number): boolean {
  if (name === 'image') return true
  if (name === 'link') return editor.isActive('link') || (!editor.state.selection.empty && editor.can().setMark('link'))
  if (name in STYLES) return editor.can().setMark('textStyle')
  const level = HEADINGS[name]
  // 光标已在这个级别里时命令无事可做，返回不可用。
  if (level) return editor.isActive('heading', { level }) || editor.can().chain().setHeading({ level }).run()
  const tool = TOOLS[name]
  if (!tool) return false
  // 没有列表工具时 schema 里没有 listItem，按名字找它的命令会抛错。
  if ((name === 'indent' || name === 'outdent') && !editor.schema.nodes.listItem) return false
  return !tooDeep(editor, tool, maxDepth) && tool.run(editor.can().chain(), '').run()
}

export function activeTools(editor: Editor, tools: readonly string[]): Flags {
  return Object.fromEntries(tools.map((name) => [name, name === 'link' ? editor.isActive('link') : (TOOLS[name]?.active?.(editor) ?? false)]))
}

// 各下拉此刻的取值，空串是「默认」或「正文」。
export function currentChoices(editor: Editor): Choices {
  const style = currentStyle(editor.state)
  return {
    block: editor.isActive('heading') ? `heading${editor.getAttributes('heading').level}` : '',
    lineHeight: currentLayout(editor.state, 'lineHeight') ?? '',
    ...Object.fromEntries(Object.entries(STYLES).map(([name, { attribute }]) => [name, String(style[attribute] ?? '')])),
  }
}

export function unusableTools(editor: Editor, tools: readonly string[], maxDepth: number): Flags {
  const off: Flags = Object.fromEntries(tools.map((name) => [name, !editor.isEditable || !usable(editor, name, maxDepth)]))
  // 一个级别都用不了时整个下拉禁用，例如光标在表格里。
  off.block = tools.filter((name) => name in HEADINGS).every((name) => off[name])
  return off
}
