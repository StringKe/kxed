import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { reorderPlugin } from '../../src/extensions/reorder.ts'

afterEach(() => {
  vi.unstubAllGlobals()
})

class Row {
  constructor(container, index, key, parentElement = null) {
    this.container = container
    this.parentElement = parentElement
    this.dataset = { livecellReorderIndex: String(index), livecellReorderKey: key }
  }
  getAttribute(name) {
    return name === 'draggable' ? 'true' : null
  }
  closest(selector) {
    if (selector === '[data-livecell-reorder-index]') return this
    return selector === '[data-livecell-reorder]' ? this.container : null
  }
}

// 表单行本身不可拖，行内元素沿 closest 找到所在行，只有手柄匹配手柄选择器。
class Inside {
  constructor(row, params) {
    this.row = row
    this.dataset = params ? { livecellReorderParams: params } : {}
    this.clicks = []
  }
  closest(selector) {
    if (selector === '[data-livecell-reorder-params]') return this.dataset.livecellReorderParams ? this : null
    return this.row.closest(selector)
  }
  click() {
    this.clicks.push({ ...this.dataset })
  }
}

class FormRow extends Row {
  getAttribute() {
    return null
  }
  getBoundingClientRect() {
    return { left: 0, top: 0 }
  }
}

function mountReorder() {
  vi.stubGlobal('Element', Object)
  let handler
  const calls = []
  reorderPlugin.setup({
    directive(name, events, callback) {
      assert.equal(name, 'reorder')
      assert.deepEqual(events, ['dragstart', 'dragover', 'dragleave', 'drop', 'dragend'])
      handler = callback
      return () => {}
    },
    request: { call: (method, params) => (calls.push([method, params]), Promise.resolve()) },
  })
  const table = {}
  const rows = ['a', 'b', 'c'].map((key, index) => new Row(table, index, key))
  const fire = (type, target, container = table) => {
    const event = { type, target, prevented: false, dataTransfer: { setData() {} }, preventDefault: () => (event.prevented = true) }
    handler(container, event, '$table.reorder')
    return event
  }
  return { calls, fire, rows, table }
}

test('dropping calls the declared action with the dragged index, drop index and key', () => {
  const { calls, fire, rows } = mountReorder()
  const foreign = new Row({}, 1, 'x')
  fire('dragstart', rows[0])
  assert.equal(fire('dragover', rows[2]).prevented, true)
  fire('drop', foreign, foreign.container)
  fire('drop', rows[2])
  fire('drop', rows[2])
  assert.deepEqual(calls, [['$table.reorder', [0, 2, 'a']]])
})

test('dragging marks the dragged row and the side it will land on', () => {
  const { fire, rows } = mountReorder()
  fire('dragstart', rows[1])
  assert.equal(rows[1].dataset.kxedDragging, 'true')
  fire('dragover', rows[2])
  assert.equal(rows[2].dataset.kxedDropPosition, 'after')
  fire('dragover', rows[0])
  assert.equal(rows[0].dataset.kxedDropPosition, 'before')
  assert.equal(rows[2].dataset.kxedDropPosition, undefined, '落点只留在当前悬停的行上')
  fire('dragover', rows[1])
  assert.equal(rows[0].dataset.kxedDropPosition, undefined, '回到被拖行本身不画落点')
  assert.equal(rows[1].dataset.kxedDropPosition, undefined)
})

test('leaving, dropping and ending a drag clear every mark', () => {
  const { fire, rows } = mountReorder()
  fire('dragstart', rows[0])
  fire('dragover', rows[1])
  fire('dragleave', rows[1])
  assert.equal(rows[1].dataset.kxedDropPosition, undefined)
  fire('dragover', rows[2])
  fire('drop', rows[2])
  assert.equal(rows[0].dataset.kxedDragging, undefined)
  assert.equal(rows[2].dataset.kxedDropPosition, undefined)

  fire('dragstart', rows[2])
  fire('dragover', rows[0])
  fire('dragend', rows[2])
  assert.equal(rows[2].dataset.kxedDragging, undefined)
  assert.equal(rows[0].dataset.kxedDropPosition, undefined)
})

test('dragging a form row by its handle clicks the handle with the move offset', () => {
  const { calls, fire, table } = mountReorder()
  const rows = [0, 1, 2].map((index) => new FormRow(table, index, ''))
  const handle = new Inside(rows[2], '["lines",2,0,{"id":"c"}]')
  fire('dragstart', new Inside(rows[2]))
  assert.equal(fire('dragover', rows[0]).prevented, false, '手柄之外起拖不算拖行')

  fire('dragstart', handle)
  // 嵌套列表里的行：容器是内层的，它没有匹配起拖容器的下标，落点向外层行找。
  const inner = {}
  const nested = new FormRow(inner, 1, '', { closest: () => rows[0] })
  assert.equal(fire('dragover', nested, inner).prevented, true)
  assert.equal(rows[0].dataset.kxedDropPosition, 'before')
  fire('drop', nested, inner)

  assert.deepEqual(handle.clicks, [{ livecellReorderParams: '["lines",2,0,{"id":"c"}]', livecellClick: '$table.reorder', livecellParams: '["lines",2,-2,{"id":"c"}]' }])
  assert.deepEqual(Object.keys(handle.dataset), ['livecellReorderParams'])
  assert.deepEqual(calls, [])
})
