import type { ChainedCommands, Editor } from '@tiptap/core'

export type Flags = Record<string, boolean>

interface Tool {
  run(chain: ChainedCommands): ChainedCommands
  active?(editor: Editor): boolean
  // 执行后当前位置会加深几层；取消同一种格式时不加深。
  deepens?(editor: Editor): number
}

function listDepth(editor: Editor): number {
  const { $from } = editor.state.selection
  return $from.depth > 0 && $from.node(-1).type.name === 'listItem' ? 0 : 2
}

// link 与 image 不在表里：它们先打开面板或选文件，不直接改文档。
export const TOOLS: Partial<Record<string, Tool>> = {
  bold: { run: (chain) => chain.toggleBold(), active: (editor) => editor.isActive('bold') },
  italic: { run: (chain) => chain.toggleItalic(), active: (editor) => editor.isActive('italic') },
  strike: { run: (chain) => chain.toggleStrike(), active: (editor) => editor.isActive('strike') },
  heading2: { run: (chain) => chain.toggleHeading({ level: 2 }), active: (editor) => editor.isActive('heading', { level: 2 }) },
  heading3: { run: (chain) => chain.toggleHeading({ level: 3 }), active: (editor) => editor.isActive('heading', { level: 3 }) },
  quote: { run: (chain) => chain.toggleBlockquote(), active: (editor) => editor.isActive('blockquote'), deepens: (editor) => (editor.isActive('blockquote') ? 0 : 1) },
  code: { run: (chain) => chain.toggleCodeBlock(), active: (editor) => editor.isActive('codeBlock') },
  bullet: { run: (chain) => chain.toggleBulletList(), active: (editor) => editor.isActive('bulletList'), deepens: listDepth },
  number: { run: (chain) => chain.toggleOrderedList(), active: (editor) => editor.isActive('orderedList'), deepens: listDepth },
  outdent: { run: (chain) => chain.liftListItem('listItem') },
  indent: { run: (chain) => chain.sinkListItem('listItem'), deepens: () => 2 },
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
  const tool = TOOLS[name]
  if (!tool) return false
  // 没有列表工具时 schema 里没有 listItem，按名字找它的命令会抛错。
  if ((name === 'indent' || name === 'outdent') && !editor.schema.nodes.listItem) return false
  return !tooDeep(editor, tool, maxDepth) && tool.run(editor.can().chain()).run()
}

export function activeTools(editor: Editor, tools: readonly string[]): Flags {
  return Object.fromEntries(tools.map((name) => [name, name === 'link' ? editor.isActive('link') : (TOOLS[name]?.active?.(editor) ?? false)]))
}

export function unusableTools(editor: Editor, tools: readonly string[], maxDepth: number): Flags {
  return Object.fromEntries(tools.map((name) => [name, !editor.isEditable || !usable(editor, name, maxDepth)]))
}
