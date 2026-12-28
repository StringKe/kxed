import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { guardedPage } from './guarded-page.mjs'

// 带 value / defaultValue 的替身控件：defaultValue 是服务端最近一次渲染的取值。
function control(harness, dataset, props) {
  const input = harness.field(harness.page.guard, dataset)
  Object.assign(input, props)
  return input
}

function guarded() {
  const harness = guardedPage()
  harness.page.guard = new harness.FakeElement({ livecellConfirmLeave: '' })
  const input = (target) => {
    harness.documentListeners.get('input')({ target })
    harness.flush()
  }
  const guardedNow = () => harness.windowListeners.has('beforeunload')
  return { ...harness, input, guardedNow }
}

test('typing a field back to its rendered value withdraws the unsaved input', () => {
  const page = guarded()
  const title = control(page, { livecellModel: 'field:title' }, { value: 'Desk', defaultValue: 'Lamp' })
  page.input(title)
  assert.equal(page.guardedNow(), true)
  title.value = 'Lamp'
  page.input(title)
  assert.equal(page.guardedNow(), false)
})

test('a checkbox group counts as reverted only when every box is back to its rendered state', () => {
  for (let size = 1; size <= 5; size++) {
    const page = guarded()
    const model = { livecellModel: 'field:tags' }
    const boxes = Array.from({ length: size }, (_, i) => {
      const initial = i % 2 === 0
      return control(page, model, { type: 'checkbox', checked: initial, defaultChecked: initial })
    })
    globalThis.document.querySelectorAll = () => boxes
    let previous = 0
    for (let step = 1; step <= 2 ** size; step++) {
      const n = step % 2 ** size
      const changes = n ^ (n >> 1)
      const index = Math.log2(previous ^ changes)
      const box = boxes[index]
      box.checked = !box.checked
      page.input(box)
      assert.equal(page.guardedNow(), changes !== 0, JSON.stringify({ size, step, changes }))
      previous = changes
    }
  }
})

test('hidden carriers cannot tell their rendered value apart and stay unsaved', () => {
  const page = guarded()
  const carrier = control(page, { livecellBind: 'field:status' }, { type: 'hidden', value: 'a', defaultValue: 'a' })
  page.input(carrier)
  assert.equal(page.guardedNow(), true)
})

test('value-changing $field actions count as unsaved input until their batch is answered', () => {
  for (const [method, params] of [
    ['$field.select', ['status', 'b']],
    ['$field.toggle', ['tags', 'y']],
    ['$field.date', ['due', '2026-01-02']],
    ['$field.add', ['lines']],
    ['$field.remove', ['lines', 0]],
    ['$field.reorder', ['lines', 0, 1]],
    ['$field.duplicate', ['lines', 0]],
    ['$field.append', ['files', [{ token: 't' }]]],
  ]) {
    const page = guarded()
    page.hooks.emit('message.sent', { event_id: 'pick', target: method, updates: [], calls: [{ method, params, metadata: {} }] })
    page.flush()
    assert.equal(page.guardedNow(), true, method)
    page.hooks.emit('message.received', { event_id: 'pick' })
    page.flush()
    assert.equal(page.guardedNow(), false, method)
  }
})

test('steps, page loads and framework namespaces are not unsaved input', () => {
  for (const [method, params] of /** @type {Array<[string, [string, ...unknown[]]]>} */ ([
    ['$field.next', ['flow']],
    ['$field.prev', ['flow']],
    ['$field.loadMore', ['country']],
    ['$field.select', ['$table.notes.sort', 'title']],
    ['$field.select', ['due:month', 24300]],
  ])) {
    const page = guarded()
    page.hooks.emit('message.sent', { event_id: 'view', target: method, updates: [], calls: [{ method, params, metadata: {} }] })
    page.flush()
    assert.equal(page.guardedNow(), false, `${method} ${params[0]}`)
  }
})
