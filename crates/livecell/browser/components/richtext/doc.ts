import type { Node, Schema } from '@tiptap/pm/model'
import { safeHref } from './link'
import { withinLimits } from './table'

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
  // 规范化之前的原样文档：不合规的属性会被 normalize 丢掉，载入前要对原文做忠实度检查。
  raw: DocJson
}

export interface FitOptions {
  levels: readonly number[]
  maxDepth: number
  protocols: readonly string[]
  offers: (target: string) => boolean
}

// 表格各节点的属性不登记：契约里没有，编辑器内部的 colspan 等不进取值。
const ATTRIBUTES: Record<string, readonly string[]> = {
  paragraph: ['textAlign', 'lineHeight'],
  heading: ['level', 'textAlign', 'lineHeight'],
  textStyle: ['color', 'background', 'size'],
  orderedList: ['start'],
  image: ['token', 'alt', 'width', 'height'],
  link: ['href', 'target'],
}
const MAX_START = 99_999
const MAX_TARGET_BYTES = 255
const ALIGNMENTS = ['left', 'center', 'right', 'justify']
const LEADINGS = ['compact', 'relaxed', 'loose']
const COLORS = ['gray', 'red', 'orange', 'green', 'blue', 'purple']
const STYLE_VALUES: Record<string, readonly string[]> = {
  color: COLORS,
  background: COLORS,
  size: ['small', 'large', 'huge'],
}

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
    // 一个属性都没有的 textStyle 等于没有样式，服务端会拒绝它。
    const marks = (node.marks ?? []).map(normalize).filter((mark) => mark.type !== 'textStyle' || mark.attrs)
    if (marks.length > 0) result.marks = marks.sort((left, right) => (left.type < right.type ? -1 : 1))
  }
  return result
}

// 与服务端 blank_node 用同一张名单；名单外的节点要交给 fit 拒绝，当成空白会在下次保存时丢掉原内容。
const BLANKABLE = new Set(['doc', 'paragraph', 'heading', 'blockquote', 'codeBlock', 'bulletList', 'orderedList', 'listItem', 'table', 'tableRow', 'tableHeader', 'tableCell', 'text', 'hardBreak'])

function isBlank(node: DocJson): boolean {
  return BLANKABLE.has(node.type) && BLANK.test(node.text ?? '') && (node.content ?? []).every(isBlank)
}

export function reading(doc: DocJson): Reading {
  const normal = normalize(doc)
  return { text: isBlank(normal) ? '' : JSON.stringify(normal), doc: normal, raw: doc }
}

// 载体的值来自服务端或草稿，不是文档时返回 null。
export function parse(raw: string): Reading | null {
  if (raw === '') return { text: '', doc: { type: 'doc' }, raw: { type: 'doc' } }
  try {
    const doc = JSON.parse(raw) as DocJson
    return doc.type === 'doc' ? reading(doc) : null
  } catch {
    return null
  }
}

function attrsOf(node: DocJson): Record<string, unknown> | null {
  const attrs = node.attrs
  if (attrs === undefined || attrs === null) return {}
  if (typeof attrs !== 'object' || Array.isArray(attrs)) return null
  return attrs
}

function absent(value: unknown): boolean {
  return value === undefined || value === null
}

// 原文里 normalize 会改掉或丢掉的东西都算不合规：未知属性、档位外的取值、空样式、非法链接，载入即锁定。
function faithfulMark(mark: DocJson, options: FitOptions): boolean {
  if (!mark || typeof mark !== 'object' || typeof mark.type !== 'string') return false
  const attrs = attrsOf(mark)
  if (!attrs || !Object.keys(attrs).every((name) => (ATTRIBUTES[mark.type] ?? []).includes(name))) return false
  if (mark.type === 'textStyle') {
    const keys = Object.keys(attrs).filter((name) => !absent(attrs[name]))
    return keys.length > 0 && keys.every((name) => STYLE_VALUES[name].includes(attrs[name] as string))
  }
  if (mark.type === 'link') {
    const href = attrs.href ?? null
    const target = attrs.target ?? null
    if ((href === null) === (target === null)) return false
    if (href !== null) return typeof href === 'string' && href === href.trim() && safeHref(href, options.protocols) !== null
    if (typeof target !== 'string' || /[\p{Cc}]/u.test(target)) return false
    const bytes = new TextEncoder().encode(target).length
    return bytes >= 1 && bytes <= MAX_TARGET_BYTES && options.offers(target)
  }
  return true
}

function faithfulNode(node: DocJson, options: FitOptions): boolean {
  if (!node || typeof node !== 'object' || typeof node.type !== 'string') return false
  const attrs = attrsOf(node)
  if (!attrs || !Object.keys(attrs).every((name) => (ATTRIBUTES[node.type] ?? []).includes(name))) return false
  const text = (name: string, values: readonly string[]) => absent(attrs[name]) || values.includes(attrs[name] as string)
  if ((node.type === 'paragraph' || node.type === 'heading') && (!text('textAlign', ALIGNMENTS) || !text('lineHeight', LEADINGS))) return false
  if (node.type === 'heading' && !options.levels.includes(attrs.level as number)) return false
  if (node.type === 'orderedList' && !absent(attrs.start)) {
    const start = attrs.start
    if (!Number.isInteger(start) || Number(start) < 1 || Number(start) > MAX_START) return false
  }
  if (node.type === 'image') {
    const side = (value: unknown) => Number.isInteger(value) && Number(value) >= 1 && Number(value) <= 65_535
    if (typeof attrs.token !== 'string' || attrs.token === '' || typeof attrs.alt !== 'string') return false
    if (!side(attrs.width) || !side(attrs.height)) return false
  }
  if (!(node.marks ?? []).every((mark) => faithfulMark(mark, options))) return false
  return (node.content ?? []).every((child) => faithfulNode(child, options))
}

// 服务端以 doc 为第 1 层、文字也算一层。
export function nodeDepth(node: Node): number {
  let below = 0
  node.forEach((child) => {
    below = Math.max(below, nodeDepth(child))
  })
  return below + 1
}

// 工具没放开的属性不在 schema 里，nodeFromJSON 会不出声地丢掉它们。
function knownAttributes(schema: Schema, node: DocJson): boolean {
  const { attrs = {} } = (schema.nodes[node.type] ?? schema.marks[node.type]).spec
  return Object.keys(node.attrs ?? {}).every((name) => name in attrs) && [...(node.content ?? []), ...(node.marks ?? [])].every((child) => knownAttributes(schema, child))
}

// 行列超限的表格不能再改，格数不齐的会被表格插件补齐，都不是原来的内容。
function sound(table: Node): boolean {
  return withinLimits(table) && table.children.every((row) => row.childCount === table.child(0).childCount)
}

// 文档里有当前 schema 没有的节点、标记、属性或标题级别时返回 null：编辑器会把放不进的内容静默丢掉，再写回就是数据丢失。
export function fit(schema: Schema, source: Reading, options: FitOptions): Node | null {
  if (!faithfulNode(source.raw, options)) return null
  if (source.text === '') return schema.topNodeType.createAndFill()
  try {
    const doc = schema.nodeFromJSON(source.doc)
    doc.check()
    if (nodeDepth(doc) > options.maxDepth) return null
    let known = knownAttributes(schema, source.doc)
    doc.descendants((node) => {
      if (node.type.name === 'heading' && !options.levels.includes(node.attrs.level)) known = false
      if (node.type.name === 'table' && !sound(node)) known = false
    })
    return known ? doc : null
  } catch {
    return null
  }
}
