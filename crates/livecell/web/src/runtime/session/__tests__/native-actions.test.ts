import { afterEach, expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { binding, Element, Input, Select, setup } from './interaction-support'

const lastCall = (host: ReturnType<typeof setup>) => defined(host.calls.at(-1), '动作调用')

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('input、change、focus、blur 各自调用独立动作，带类型化取值与批量 model 更新', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name', livecellEvents: 'input,change,focus,blur' })
  input.value = 'Alice'
  for (const [event, attribute, method] of [
    ['input', 'Input', 'search'],
    ['change', 'Change', 'select'],
    ['focusin', 'Focus', 'opened'],
    ['focusout', 'Blur', 'validate'],
  ] as const) {
    input.dataset[`livecellOn${attribute}`] = binding(method, { params: [42], metadata: { source: 'field' }, value: true })
    const fired = host.fire(event, input)
    const call = lastCall(host)
    expect(call[0]).toBe(method)
    expect(call[2]).toStrictEqual([42, 'Alice'])
    expect(call[3]).toStrictEqual({ source: 'field' })
    expect(call[4]).toStrictEqual([{ path: 'field:name', value: 'Alice' }])
    expect(fired.defaultPrevented).toBe(false)
  }
  expect(host.updates.length).toBe(0)
  expect(vi.getTimerCount()).toBe(0)
  input.type = 'checkbox'
  input.checked = true
  host.fire('change', input)
  expect(lastCall(host)[2]).toStrictEqual([42, true])
})

it('键盘动作按按键过滤与 self 修饰符触发，不影响其他原生事件', () => {
  const host = setup()
  const input = new Input({ livecellOnKeydown: binding('search', { key: 'Enter', prevent: true, value: true }) })
  input.value = 'rust'
  expect(host.fire('keydown', input, { key: 'Escape' }).defaultPrevented).toBe(false)
  expect(host.calls.length).toBe(0)
  expect(host.fire('keydown', input, { key: 'Enter' }).defaultPrevented).toBe(true)
  expect(host.calls[0]?.[2]).toStrictEqual(['rust'])
  const parent = new Element({ livecellOnClick: binding('parent', { self: true }) })
  const child = new Element({}, parent)
  expect(host.fire('click', child).defaultPrevented).toBe(false)
  expect(host.calls.length).toBe(1)
  expect(host.fire('click', parent).defaultPrevented).toBe(true)
  expect(lastCall(host)[0]).toBe('parent')
  const form = new Element({ livecellOnSubmit: binding('save') })
  expect(host.fire('submit', form).defaultPrevented).toBe(true)
  expect(lastCall(host)[0]).toBe('save')
})

it('只绑动作的复选框组、单选组与多选下拉保持类型化的选中值', () => {
  const host = setup()
  const group = new Element({ livecellField: 'roles' })
  const inputs = ['admin', 'editor', 'other'].map((value) => {
    const input = new Input({ livecellValue: 'array', livecellOnChange: binding('select', { value: true }) }, group)
    input.type = 'checkbox'
    input.name = value === 'other' ? 'unrelated' : 'roles'
    input.value = value
    input.checked = true
    return input
  })
  const first = defined(inputs[0], '第一个选项')
  const second = defined(inputs[1], '第二个选项')
  Object.assign(group, { querySelectorAll: () => inputs })
  host.fire('change', first)
  expect(lastCall(host)[2]).toStrictEqual([['admin', 'editor']])
  for (const input of inputs) {
    input.type = 'radio'
    delete input.dataset['livecellValue']
  }
  first.checked = false
  host.fire('change', second)
  expect(lastCall(host)[2]).toStrictEqual(['editor'])
  const select = new Select({ livecellValue: 'array', livecellOnChange: binding('select', { value: true }) })
  select.options = [
    { value: 'a', selected: true },
    { value: 'b', selected: false },
    { value: 'c', selected: true },
  ]
  host.fire('change', select)
  expect(lastCall(host)[2]).toStrictEqual([['a', 'c']])
})

it('防抖动作用最新一次事件的值，不同事件的计时器互相独立', () => {
  const host = setup()
  const input = new Input({ livecellOnInput: binding('search', { debounce: 100, value: true }), livecellOnBlur: binding('validate', { debounce: 50, value: true }) })
  input.value = 'A'
  host.fire('input', input)
  vi.advanceTimersByTime(50)
  input.value = 'AB'
  host.fire('input', input)
  host.fire('focusout', input)
  vi.advanceTimersByTime(50)
  expect(host.calls.map((call) => [call[0], call[2]])).toStrictEqual([['validate', ['AB']]])
  vi.advanceTimersByTime(50)
  expect(host.calls.map((call) => [call[0], call[2]])).toStrictEqual([
    ['validate', ['AB']],
    ['search', ['AB']],
  ])
})

it('在途的 focus 动作不丢弃之后的 blur 与 input 事件', () => {
  const host = setup()
  const input = new Input({ kxedBusy: 'true', livecellOnFocus: binding('opened'), livecellOnBlur: binding('closed'), livecellOnInput: binding('search'), livecellOnClick: binding('clicked') })
  host.fire('focusin', input)
  host.fire('input', input)
  host.fire('focusout', input)
  host.fire('click', input)
  expect(host.calls.map((call) => call[0])).toStrictEqual(['opened', 'search', 'closed'])
})

it('页面替换、clear 或元素断开后节流动作停止', () => {
  const host = setup()
  const input = new Input({ livecellOnInput: binding('search', { throttle: 100, value: true }) })
  input.value = 'A'
  host.fire('input', input)
  input.value = 'B'
  host.fire('input', input)
  vi.advanceTimersByTime(100)
  expect(host.calls.map((call) => call[2])).toStrictEqual([['A'], ['B']])
  host.fire('input', input)
  host.page('page-b')
  vi.advanceTimersByTime(100)
  expect(host.calls.length).toBe(2)
  host.fire('input', input)
  input.isConnected = false
  vi.advanceTimersByTime(100)
  expect(host.calls.length).toBe(2)
  input.isConnected = true
  host.fire('input', input)
  host.interactions.clear()
  vi.advanceTimersByTime(100)
  expect(host.calls.length).toBe(2)
})

it('动作数据或取值无效时报错，不执行表达式也不发 model', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:query', livecellOnInput: 'alert(1)' })
  host.fire('input', input)
  input.dataset['livecellOnInput'] = binding('bad', { params: {} })
  host.fire('input', input)
  const container = new Element({ livecellOnClick: binding('bad', { value: true }) })
  host.fire('click', container)
  vi.advanceTimersByTime(200)
  expect(host.errors.length).toBe(3)
  expect(host.calls.length).toBe(0)
  expect(host.updates.length).toBe(0)
})
