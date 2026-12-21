import { Extension, Mark, type Attribute, type CommandProps } from '@tiptap/core'
import type { Mark as MarkInstance, Node } from '@tiptap/pm/model'
import type { EditorState } from '@tiptap/pm/state'

type StyleAttribute = 'color' | 'background' | 'size'
type LayoutAttribute = 'textAlign' | 'lineHeight'

// 档位名与服务端同一张表。文档只存档位名，颜色、字号与行距的取值在 richtext-body.css。
const COLORS = ['gray', 'red', 'orange', 'green', 'blue', 'purple']
export const STYLES: Record<string, { attribute: StyleAttribute; values: readonly string[]; data: string }> = {
  textColor: { attribute: 'color', values: COLORS, data: 'data-kxed-text-color' },
  highlight: { attribute: 'background', values: COLORS, data: 'data-kxed-text-background' },
  fontSize: { attribute: 'size', values: ['small', 'large', 'huge'], data: 'data-kxed-text-size' },
}
export const ALIGNMENTS: Record<string, string> = { alignLeft: 'left', alignCenter: 'center', alignRight: 'right', alignJustify: 'justify' }

// 只认 to_html 与编辑器自己写的 data 属性：别处粘贴来的内联颜色、字号与对齐不带进来。
function preset(data: string, name: string, values: readonly string[]): Attribute {
  return {
    default: null,
    validate(value: unknown) {
      if (value !== null && !values.includes(value as string)) throw new RangeError(`Unknown ${name}: ${JSON.stringify(value)}`)
    },
    parseHTML: (element) => values.find((value) => value === element.getAttribute(data)) ?? null,
    renderHTML: (attributes) => (attributes[name] ? { [data]: attributes[name] } : {}),
  }
}

// 只注册已放开的工具对应的属性，没放开的在载入时就能认出来，粘贴时也带不进来。
export function textStyle(tools: readonly string[]) {
  const enabled = Object.entries(STYLES).filter(([tool]) => tools.includes(tool))
  return Mark.create({
    name: 'textStyle',
    // 渲染在加粗等标记的外层、链接的里层，下划线与删除线才跟着文字颜色走。
    priority: 900,
    addAttributes: () => Object.fromEntries(enabled.map(([, { attribute, values, data }]) => [attribute, preset(data, attribute, values)])),
    parseHTML: () => [{ tag: 'span', getAttrs: (element) => (enabled.some(([, { values, data }]) => values.includes(element.getAttribute(data) ?? '')) ? null : false) }],
    renderHTML: ({ HTMLAttributes }) => ['span', HTMLAttributes, 0],
  })
}

export function textLayout(tools: readonly string[]) {
  const alignments = Object.entries(ALIGNMENTS).flatMap(([tool, value]) => (tools.includes(tool) ? [value] : []))
  const attributes = {
    ...(alignments.length > 0 && { textAlign: preset('data-kxed-text-align', 'textAlign', alignments) }),
    ...(tools.includes('lineHeight') && { lineHeight: preset('data-kxed-line-height', 'lineHeight', ['compact', 'relaxed', 'loose']) }),
  }
  return Extension.create({ name: 'textLayout', addGlobalAttributes: () => [{ types: ['paragraph', 'heading'], attributes }] })
}

// 一段文字上只有一个 textStyle，改一个属性时要逐段并进原有的另外两个；三个都空了就去掉标记。
export function setStyle(attribute: StyleAttribute, value: string | null) {
  return ({ state, tr, dispatch }: CommandProps): boolean => {
    if (!dispatch) return true
    const type = state.schema.marks.textStyle
    const merged = (marks: readonly MarkInstance[]) => {
      const attrs = { ...type.isInSet(marks)?.attrs, [attribute]: value }
      return Object.values(attrs).some(Boolean) ? type.create(attrs) : null
    }
    const { empty, ranges, $from } = tr.selection
    if (empty) {
      const mark = merged(state.storedMarks ?? $from.marks())
      if (mark) tr.addStoredMark(mark)
      else tr.removeStoredMark(type)
      return true
    }
    for (const range of ranges) {
      tr.doc.nodesBetween(range.$from.pos, range.$to.pos, (node, pos) => {
        if (!node.isText) return
        const from = Math.max(pos, range.$from.pos)
        const to = Math.min(pos + node.nodeSize, range.$to.pos)
        const mark = merged(node.marks)
        if (mark) tr.addMark(from, to, mark)
        else tr.removeMark(from, to, type)
      })
    }
    return true
  }
}

// 光标处接着打字会带上的样式；有选区时取第一段文字的。
export function currentStyle({ doc, selection, storedMarks }: EditorState): Record<string, string | null> {
  const { empty, from, to, $from } = selection
  let marks: readonly MarkInstance[] | null = empty ? (storedMarks ?? $from.marks()) : null
  if (!empty) doc.nodesBetween(from, to, (node) => void (marks ??= node.isText ? node.marks : null))
  return marks?.find((mark) => mark.type.name === 'textStyle')?.attrs ?? {}
}

function layoutBlocks({ doc, selection }: Pick<EditorState, 'doc' | 'selection'>, attribute: LayoutAttribute): { node: Node; pos: number }[] {
  const blocks: { node: Node; pos: number }[] = []
  for (const { $from, $to } of selection.ranges) {
    doc.nodesBetween($from.pos, $to.pos, (node, pos) => {
      if (attribute in node.attrs) blocks.push({ node, pos })
    })
  }
  return blocks
}

// 所选段落的取值，不一致时返回 null。
export function currentLayout(state: Pick<EditorState, 'doc' | 'selection'>, attribute: LayoutAttribute): string | null {
  const values = new Set(layoutBlocks(state, attribute).map(({ node }) => node.attrs[attribute] as string | null))
  return values.size === 1 ? [...values][0] : null
}

export function setLayout(attribute: LayoutAttribute, value: string | null) {
  return ({ tr, dispatch }: CommandProps): boolean => {
    const blocks = layoutBlocks(tr, attribute)
    if (dispatch) for (const { pos } of blocks) tr.setNodeAttribute(pos, attribute, value)
    return blocks.length > 0
  }
}

// 所选段落都已是这个对齐时再点一次取消，回到跟随文字方向。
export function toggleAlignment(value: string) {
  return (props: CommandProps): boolean => setLayout('textAlign', currentLayout(props.tr, 'textAlign') === value ? null : value)(props)
}

const CLEARED = ['bold', 'italic', 'underline', 'strike', 'textStyle']

// 链接、标题级别与列表保留。
export function clearFormat(props: CommandProps): boolean {
  const { state, tr, dispatch } = props
  if (!dispatch) return true
  const types = CLEARED.flatMap((name) => state.schema.marks[name] ?? [])
  const kept = (state.storedMarks ?? tr.selection.$from.marks()).filter((mark) => !types.includes(mark.type))
  for (const { $from, $to } of tr.selection.ranges) for (const type of types) tr.removeMark($from.pos, $to.pos, type)
  setLayout('textAlign', null)(props)
  setLayout('lineHeight', null)(props)
  // 光标处接着打的字也不再带格式；改动文档会清掉它，所以最后写。
  if (tr.selection.empty) tr.setStoredMarks(kept)
  return true
}
