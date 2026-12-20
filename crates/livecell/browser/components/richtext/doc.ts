import type { Node, Schema } from '@tiptap/pm/model'

export interface DocJson {
  type: string
  attrs?: Record<string, unknown>
  content?: DocJson[]
  text?: string
  marks?: DocJson[]
}

// 载体里的一份文档：text 是规范串，空白文档是空串，与服务端的 null 对应。
export interface Reading {
  text: string
  doc: DocJson
}

const ATTRIBUTES: Record<string, readonly string[]> = {
  heading: ['level'],
  orderedList: ['start'],
  image: ['token', 'alt', 'width', 'height'],
  link: ['href', 'target'],
}
const MAX_START = 99_999

// 与服务端的空白判定一致：Unicode White_Space 加 U+FEFF，\s 少一个 U+0085。
const BLANK = /^[\s\u0085]*$/

function attribute(name: string, value: unknown): unknown {
  if (name === 'alt') return value ?? ''
  if (name === 'start') return Number.isInteger(value) && Number(value) > 1 && Number(value) <= MAX_START ? value : null
  return value ?? null
}

// 键序与属性集固定，同一份文档不管来自编辑器还是服务端都得到同一个字符串。
export function normalize(node: DocJson): DocJson {
  const result: DocJson = { type: node.type }
  const attrs: Record<string, unknown> = {}
  for (const name of ATTRIBUTES[node.type] ?? []) {
    const value = attribute(name, node.attrs?.[name])
    if (value !== null) attrs[name] = value
  }
  if (Object.keys(attrs).length > 0) result.attrs = attrs
  if (node.content?.length) result.content = node.content.map(normalize)
  if (node.text !== undefined) {
    result.text = node.text
    if (node.marks?.length) result.marks = node.marks.map(normalize).sort((left, right) => (left.type < right.type ? -1 : 1))
  }
  return result
}

// 与服务端 blank_node 用同一张名单；名单外的节点要交给 fit 拒绝，当成空白会在下次保存时丢掉原内容。
const BLANKABLE = new Set(['doc', 'paragraph', 'heading', 'blockquote', 'codeBlock', 'bulletList', 'orderedList', 'listItem', 'text', 'hardBreak'])

function isBlank(node: DocJson): boolean {
  return BLANKABLE.has(node.type) && BLANK.test(node.text ?? '') && (node.content ?? []).every(isBlank)
}

export function reading(doc: DocJson): Reading {
  const normal = normalize(doc)
  return { text: isBlank(normal) ? '' : JSON.stringify(normal), doc: normal }
}

// 载体的值来自服务端或草稿，不是文档时返回 null。
export function parse(raw: string): Reading | null {
  if (raw === '') return { text: '', doc: { type: 'doc' } }
  try {
    const doc = JSON.parse(raw) as DocJson
    return doc.type === 'doc' ? reading(doc) : null
  } catch {
    return null
  }
}

// 文档里有当前 schema 没有的节点、标记或标题级别时返回 null：编辑器会把放不进的内容静默丢掉，再写回就是数据丢失。
export function fit(schema: Schema, levels: readonly number[], source: Reading): Node | null {
  if (source.text === '') return schema.topNodeType.createAndFill()
  try {
    const doc = schema.nodeFromJSON(source.doc)
    doc.check()
    let known = true
    doc.descendants((node) => {
      if (node.type.name === 'heading' && !levels.includes(node.attrs.level)) known = false
    })
    return known ? doc : null
  } catch {
    return null
  }
}
