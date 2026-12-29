import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { treePlugin } from '../tree'
import { dropPosition, treeKeyAction } from '../tree-keys'

const items = [
  { id: 'docs', level: 1, expanded: true },
  { id: 'readme', level: 2, expanded: null },
  { id: 'src', level: 1, expanded: false },
]

it('上下方向键在可见节点间移动，到两端停住', () => {
  expect(treeKeyAction(items, 0, 'ArrowDown')).toStrictEqual({ kind: 'focus', index: 1 })
  expect(treeKeyAction(items, 1, 'ArrowUp')).toStrictEqual({ kind: 'focus', index: 0 })
  expect(treeKeyAction(items, 2, 'ArrowDown')).toBe(null)
  expect(treeKeyAction(items, 0, 'ArrowUp')).toBe(null)
  expect(treeKeyAction(items, 1, 'Home')).toStrictEqual({ kind: 'focus', index: 0 })
  expect(treeKeyAction(items, 0, 'End')).toStrictEqual({ kind: 'focus', index: 2 })
})

it('右键展开收起的节点或进入已展开的节点，左键收起或回到父节点', () => {
  expect(treeKeyAction(items, 2, 'ArrowRight')).toStrictEqual({ kind: 'call', operation: 'expand', id: 'src' })
  expect(treeKeyAction(items, 0, 'ArrowRight')).toStrictEqual({ kind: 'focus', index: 1 })
  expect(treeKeyAction(items, 1, 'ArrowRight')).toBe(null)
  expect(treeKeyAction(items, 0, 'ArrowLeft')).toStrictEqual({ kind: 'call', operation: 'collapse', id: 'docs' })
  expect(treeKeyAction(items, 1, 'ArrowLeft')).toStrictEqual({ kind: 'focus', index: 0 })
  expect(treeKeyAction(items, 2, 'ArrowLeft')).toBe(null)
})

it('rtl 下左键展开或进入，右键收起或回到父节点', () => {
  expect(treeKeyAction(items, 2, 'ArrowLeft', true)).toStrictEqual({ kind: 'call', operation: 'expand', id: 'src' })
  expect(treeKeyAction(items, 0, 'ArrowLeft', true)).toStrictEqual({ kind: 'focus', index: 1 })
  expect(treeKeyAction(items, 0, 'ArrowRight', true)).toStrictEqual({ kind: 'call', operation: 'collapse', id: 'docs' })
  expect(treeKeyAction(items, 1, 'ArrowRight', true)).toStrictEqual({ kind: 'focus', index: 0 })
})

it('Enter 选中、空格勾选，其他按键交还给浏览器', () => {
  expect(treeKeyAction(items, 0, 'Enter')).toStrictEqual({ kind: 'activate', target: 'label' })
  expect(treeKeyAction(items, 0, ' ')).toStrictEqual({ kind: 'activate', target: 'checkbox' })
  expect(treeKeyAction(items, 0, 'a')).toBe(null)
  expect(treeKeyAction(items, 5, 'ArrowDown')).toBe(null)
})

it('放置位置把一行分成 before、inside、after 三段', () => {
  expect(dropPosition(2, 32)).toBe('before')
  expect(dropPosition(16, 32)).toBe('inside')
  expect(dropPosition(30, 32)).toBe('after')
  expect(dropPosition(5, 0)).toBe('inside')
})

let focused: FakeElement | null = null

class FakeElement {
  attributes: Record<string, string>
  dataset: Record<string, string>
  classes: Set<string>
  children: FakeElement[] = []
  parent: FakeElement | null = null
  tabIndex = -1
  clicked = 0
  classList = { contains: (name: string) => this.classes.has(name) }

  constructor(attributes: Record<string, string> = {}, dataset: Record<string, string> = {}, classes: string[] = []) {
    this.attributes = attributes
    this.dataset = dataset
    this.classes = new Set(classes)
  }
  append(child: FakeElement) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name: string) {
    return this.attributes[name] ?? null
  }
  matches(selector: string) {
    if (selector === '[role="treeitem"]') return this.attributes.role === 'treeitem'
    if (selector === '[data-livecell-tree]') return this.dataset.livecellTree !== undefined
    const [, name, click] = selector.match(/^\.([\w-]+)(\[data-livecell-click\])?$/) ?? []
    return Boolean(name) && this.classes.has(name) && (!click || this.dataset.livecellClick !== undefined)
  }
  closest(selector: string): FakeElement | null {
    if (this.matches(selector)) return this
    return this.parent?.closest(selector) ?? null
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  querySelector(selector: string) {
    return this.querySelectorAll(selector)[0] ?? null
  }
  contains(other: FakeElement | null): boolean {
    return other !== null && (other === this || this.contains(other.parent))
  }
  focus() {
    focused = this
  }
  click() {
    this.clicked += 1
  }
  getBoundingClientRect() {
    return { top: 100, height: 32 }
  }
}

function treeItem(tree: FakeElement, id: string, level: number, expanded: boolean | null) {
  const attributes: Record<string, string> = { role: 'treeitem', 'aria-level': String(level), draggable: 'true' }
  if (expanded !== null) attributes['aria-expanded'] = String(expanded)
  const item = tree.append(new FakeElement(attributes, { kxedTreeId: id }))
  const row = item.append(new FakeElement({}, {}, ['kxed-tree-row']))
  row.append(new FakeElement({}, { livecellClick: '$tree.files.$check' }, ['kxed-tree-checkbox']))
  const label = row.append(new FakeElement({}, { livecellClick: '$tree.files.$select' }, ['kxed-tree-label']))
  return { item, label }
}

function mountTree() {
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('getComputedStyle', () => ({ direction: 'ltr' }))
  const calls: [string, unknown][] = []
  let handler: KxedDirectiveHandler = () => {}
  const kxed = fake<KxedBrowser>({
    directive(name: string, events: string[], callback: KxedDirectiveHandler) {
      expect(name).toBe('tree')
      expect(events.includes('keydown') && events.includes('drop')).toBeTruthy()
      handler = callback
      return () => {}
    },
    hook: () => () => {},
    request: { call: (method: string, params: unknown) => (calls.push([method, params]), Promise.resolve({})) },
  })
  treePlugin.setup(kxed)
  const tree = new FakeElement({ role: 'tree' }, { livecellTree: '$tree.files', kxedTreeDraggable: 'true' })
  const docs = treeItem(tree, 'docs', 1, true)
  const readme = treeItem(docs.item, 'readme', 2, null)
  const src = treeItem(tree, 'src', 1, false)
  const fire = (type: string, target: FakeElement, extra = {}) => {
    const event = { type, target, key: '', clientY: 0, preventDefault: vi.fn<() => void>(), ...extra }
    handler(fake<HTMLElement>(tree), fake<Event>(event), '$tree.files')
    return event
  }
  return { calls, fire, docs, readme, src }
}

it('键盘移动漫游 tabindex，展开经服务端，并能激活行', () => {
  const { calls, fire, docs, readme, src } = mountTree()
  const down = fire('keydown', docs.item, { key: 'ArrowDown' })
  expect(down.preventDefault.mock.calls.length).toBe(1)
  expect(focused).toBe(readme.item)
  expect(readme.item.tabIndex).toBe(0)
  expect(docs.item.tabIndex).toBe(-1)

  fire('keydown', src.item, { key: 'ArrowRight' })
  expect(calls).toStrictEqual([['$tree.files.$expand', ['src']]])

  fire('keydown', readme.item, { key: 'Enter' })
  expect(readme.label.clicked).toBe(1)
  const typed = fire('keydown', readme.label, { key: 'ArrowDown' })
  expect(typed.preventDefault.mock.calls.length, '焦点不在 treeitem 本身时不拦截').toBe(0)
})

it('放到某行上时按悬停的区段提出移动', () => {
  const { calls, fire, readme, src } = mountTree()
  fire('dragstart', readme.item, { dataTransfer: { setData: vi.fn<() => void>() } })
  expect(readme.item.dataset.kxedDragging).toBe('true')
  const over = fire('dragover', src.item, { clientY: 102, dataTransfer: {} })
  expect(over.preventDefault.mock.calls.length).toBe(1)
  expect(src.item.dataset.kxedDrop).toBe('before')
  fire('drop', src.item, { clientY: 102 })
  expect(calls).toStrictEqual([['$tree.files.$move', ['readme', 'src', 'before']]])
  expect(src.item.dataset.kxedDrop).toBe(undefined)
  expect(readme.item.dataset.kxedDragging).toBe(undefined)
})
