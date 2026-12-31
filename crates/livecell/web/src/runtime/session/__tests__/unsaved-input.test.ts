import { expect, it } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { guardedPage, type GuardedElement, type GuardedPage } from './guarded-page'

// 带 value / defaultValue 的替身控件：defaultValue 是服务端最近一次渲染的取值。
function control<T extends object>(harness: GuardedPage, dataset: Record<string, string>, props: T) {
  const input = harness.field(harness.page.guard, dataset)
  return Object.assign(input, props)
}

function guarded() {
  const harness = guardedPage()
  harness.page.guard = new harness.FakeElement({ livecellConfirmLeave: '' })
  const input = (target: GuardedElement) => {
    defined(harness.documentListeners.get('input'), 'input 监听')({ target })
    harness.flush()
  }
  const guardedNow = () => harness.windowListeners.has('beforeunload')
  return { ...harness, input, guardedNow }
}

it('字段改回渲染值时撤销未保存状态', () => {
  const page = guarded()
  const title = control(page, { livecellModel: 'field:title' }, { value: 'Desk', defaultValue: 'Lamp' })
  page.input(title)
  expect(page.guardedNow()).toBe(true)
  title.value = 'Lamp'
  page.input(title)
  expect(page.guardedNow()).toBe(false)
})

it('复选框组要全部回到渲染状态才算改回', () => {
  for (let size = 1; size <= 5; size++) {
    const page = guarded()
    const model = { livecellModel: 'field:tags' }
    const boxes = Array.from({ length: size }, (_, i) => {
      const initial = i % 2 === 0
      return control(page, model, { type: 'checkbox', checked: initial, defaultChecked: initial })
    })
    Object.assign(document, { querySelectorAll: (selector: string) => (selector === '.kxed-resource-form-unsaved' ? [] : boxes) })
    let previous = 0
    for (let step = 1; step <= 2 ** size; step++) {
      const n = step % 2 ** size
      const changes = n ^ (n >> 1)
      const index = Math.log2(previous ^ changes)
      const box = defined(boxes[index], `第 ${index} 个复选框`)
      box.checked = !box.checked
      page.input(box)
      expect(page.guardedNow(), JSON.stringify({ size, step, changes })).toBe(changes !== 0)
      previous = changes
    }
  }
})

it('隐藏载体分辨不出渲染值，保持未保存', () => {
  const page = guarded()
  const carrier = control(page, { livecellBind: 'field:status' }, { type: 'hidden', value: 'a', defaultValue: 'a' })
  page.input(carrier)
  expect(page.guardedNow()).toBe(true)
})

it('改值的 $field 操作在批次收到应答前算未保存输入', () => {
  const cases: [string, unknown[]][] = [
    ['$field.select', ['status', 'b']],
    ['$field.toggle', ['tags', 'y']],
    ['$field.date', ['due', '2026-01-02']],
    ['$field.add', ['lines']],
    ['$field.remove', ['lines', 0]],
    ['$field.reorder', ['lines', 0, 1]],
    ['$field.duplicate', ['lines', 0]],
    ['$field.append', ['files', [{ token: 't' }]]],
  ]
  for (const [method, params] of cases) {
    const page = guarded()
    page.hooks.emit('message.sent', { event_id: 'pick', target: method, updates: [], calls: [{ method, params, metadata: {} }] })
    page.flush()
    expect(page.guardedNow(), method).toBe(true)
    page.hooks.emit('message.received', { event_id: 'pick' })
    page.flush()
    expect(page.guardedNow(), method).toBe(false)
  }
})

it('步骤切换、加载更多与框架命名空间不算未保存输入', () => {
  const cases: [string, [string, ...unknown[]]][] = [
    ['$field.next', ['flow']],
    ['$field.prev', ['flow']],
    ['$field.loadMore', ['country']],
    ['$field.select', ['$table.notes.sort', 'title']],
    ['$field.select', ['due:month', 24300]],
  ]
  for (const [method, params] of cases) {
    const page = guarded()
    page.hooks.emit('message.sent', { event_id: 'view', target: method, updates: [], calls: [{ method, params, metadata: {} }] })
    page.flush()
    expect(page.guardedNow(), `${method} ${params[0]}`).toBe(false)
  }
})
