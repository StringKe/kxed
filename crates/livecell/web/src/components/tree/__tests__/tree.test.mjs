import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { treePlugin } from '../tree'
import { dropPosition, treeKeyAction } from '../tree-keys'

const items = [
  { id: 'docs', level: 1, expanded: true },
  { id: 'readme', level: 2, expanded: null },
  { id: 'src', level: 1, expanded: false },
]

test('arrow keys move through visible items and stop at the ends', () => {
  assert.deepEqual(treeKeyAction(items, 0, 'ArrowDown'), { kind: 'focus', index: 1 })
  assert.deepEqual(treeKeyAction(items, 1, 'ArrowUp'), { kind: 'focus', index: 0 })
  assert.equal(treeKeyAction(items, 2, 'ArrowDown'), null)
  assert.equal(treeKeyAction(items, 0, 'ArrowUp'), null)
  assert.deepEqual(treeKeyAction(items, 1, 'Home'), { kind: 'focus', index: 0 })
  assert.deepEqual(treeKeyAction(items, 0, 'End'), { kind: 'focus', index: 2 })
})

test('right expands a closed node or enters an open one, left collapses or climbs to the parent', () => {
  assert.deepEqual(treeKeyAction(items, 2, 'ArrowRight'), { kind: 'call', operation: 'expand', id: 'src' })
  assert.deepEqual(treeKeyAction(items, 0, 'ArrowRight'), { kind: 'focus', index: 1 })
  assert.equal(treeKeyAction(items, 1, 'ArrowRight'), null)
  assert.deepEqual(treeKeyAction(items, 0, 'ArrowLeft'), { kind: 'call', operation: 'collapse', id: 'docs' })
  assert.deepEqual(treeKeyAction(items, 1, 'ArrowLeft'), { kind: 'focus', index: 0 })
  assert.equal(treeKeyAction(items, 2, 'ArrowLeft'), null)
})

test('in rtl left expands or enters and right collapses or climbs', () => {
  assert.deepEqual(treeKeyAction(items, 2, 'ArrowLeft', true), { kind: 'call', operation: 'expand', id: 'src' })
  assert.deepEqual(treeKeyAction(items, 0, 'ArrowLeft', true), { kind: 'focus', index: 1 })
  assert.deepEqual(treeKeyAction(items, 0, 'ArrowRight', true), { kind: 'call', operation: 'collapse', id: 'docs' })
  assert.deepEqual(treeKeyAction(items, 1, 'ArrowRight', true), { kind: 'focus', index: 0 })
})

test('enter selects and space checks, other keys are left to the browser', () => {
  assert.deepEqual(treeKeyAction(items, 0, 'Enter'), { kind: 'activate', target: 'label' })
  assert.deepEqual(treeKeyAction(items, 0, ' '), { kind: 'activate', target: 'checkbox' })
  assert.equal(treeKeyAction(items, 0, 'a'), null)
  assert.equal(treeKeyAction(items, 5, 'ArrowDown'), null)
})

test('drop position splits the row into before, inside and after bands', () => {
  assert.equal(dropPosition(2, 32), 'before')
  assert.equal(dropPosition(16, 32), 'inside')
  assert.equal(dropPosition(30, 32), 'after')
  assert.equal(dropPosition(5, 0), 'inside')
})

class FakeElement {
  constructor(attributes = {}, dataset = {}, classes = []) {
    this.attributes = attributes
    this.dataset = dataset
    this.classes = new Set(classes)
    this.children = []
    this.parent = null
    this.tabIndex = -1
    this.clicked = 0
    this.classList = { contains: (name) => this.classes.has(name) }
  }
  append(child) {
    child.parent = this
    this.children.push(child)
    return child
  }
  getAttribute(name) {
    return this.attributes[name] ?? null
  }
  matches(selector) {
    if (selector === '[role="treeitem"]') return this.attributes.role === 'treeitem'
    if (selector === '[data-livecell-tree]') return this.dataset.livecellTree !== undefined
    const [, name, click] = selector.match(/^\.([\w-]+)(\[data-livecell-click\])?$/) || []
    return Boolean(name) && this.classes.has(name) && (!click || this.dataset.livecellClick !== undefined)
  }
  closest(selector) {
    for (let element = this; element; element = element.parent) if (element.matches(selector)) return element
    return null
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
  contains(other) {
    for (let element = other; element; element = element.parent) if (element === this) return true
    return false
  }
  focus() {
    globalThis.focused = this
  }
  click() {
    this.clicked += 1
  }
  getBoundingClientRect() {
    return { top: 100, height: 32 }
  }
}

function treeItem(tree, id, level, expanded) {
  const attributes = { role: 'treeitem', 'aria-level': String(level), draggable: 'true' }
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
  const calls = []
  let handler
  const kxed = {
    directive(name, events, callback) {
      assert.equal(name, 'tree')
      assert.ok(events.includes('keydown') && events.includes('drop'))
      handler = callback
      return () => {}
    },
    hook: () => () => {},
    request: { call: (method, params) => (calls.push([method, params]), Promise.resolve({})) },
  }
  treePlugin.setup(kxed)
  const tree = new FakeElement({ role: 'tree' }, { livecellTree: '$tree.files', kxedTreeDraggable: 'true' })
  const docs = treeItem(tree, 'docs', 1, true)
  const readme = treeItem(docs.item, 'readme', 2, null)
  const src = treeItem(tree, 'src', 1, false)
  const fire = (type, target, extra = {}) => {
    const event = { type, target, key: '', clientY: 0, preventDefault: vi.fn(), ...extra }
    handler(tree, event, '$tree.files')
    return event
  }
  return { calls, fire, docs, readme, src }
}

test('keyboard moves the roving tabindex, expands through the server and activates rows', () => {
  const { calls, fire, docs, readme, src } = mountTree()
  const down = fire('keydown', docs.item, { key: 'ArrowDown' })
  assert.equal(down.preventDefault.mock.calls.length, 1)
  assert.equal(globalThis.focused, readme.item)
  assert.equal(readme.item.tabIndex, 0)
  assert.equal(docs.item.tabIndex, -1)

  fire('keydown', src.item, { key: 'ArrowRight' })
  assert.deepEqual(calls, [['$tree.files.$expand', ['src']]])

  fire('keydown', readme.item, { key: 'Enter' })
  assert.equal(readme.label.clicked, 1)
  const typed = fire('keydown', readme.label, { key: 'ArrowDown' })
  assert.equal(typed.preventDefault.mock.calls.length, 0, '焦点不在 treeitem 本身时不拦截')
})

test('dropping onto a row proposes a move with the hovered band', () => {
  const { calls, fire, readme, src } = mountTree()
  fire('dragstart', readme.item, { dataTransfer: { setData: vi.fn() } })
  assert.equal(readme.item.dataset.kxedDragging, 'true')
  const over = fire('dragover', src.item, { clientY: 102, dataTransfer: {} })
  assert.equal(over.preventDefault.mock.calls.length, 1)
  assert.equal(src.item.dataset.kxedDrop, 'before')
  fire('drop', src.item, { clientY: 102 })
  assert.deepEqual(calls, [['$tree.files.$move', ['readme', 'src', 'before']]])
  assert.equal(src.item.dataset.kxedDrop, undefined)
  assert.equal(readme.item.dataset.kxedDragging, undefined)
})
