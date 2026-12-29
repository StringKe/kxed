import { afterEach, expect, it, vi } from 'vite-plus/test'
import { KxedCommandError } from '#runtime/protocol/errors'
import { binding, Element, Input, setup } from './interaction-support'

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('live 输入按防抖发送，blur、change、focus 与回车可以立即更新', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  input.value = 'A'
  host.fire('input', input)
  vi.advanceTimersByTime(100)
  input.value = 'AB'
  host.fire('input', input)
  vi.advanceTimersByTime(149)
  expect(host.updates.length).toBe(0)
  vi.advanceTimersByTime(1)
  expect(host.updates[0]?.[2]).toBe('AB')
  input.dataset['livecellEvents'] = 'blur,focus,change,enter'
  for (const event of ['input', 'keyup']) host.fire(event, input, { key: 'Enter' })
  host.fire('keydown', input, { key: 'Escape' })
  expect(host.updates.length).toBe(1)
  for (const event of ['focusin', 'focusout', 'change', 'keydown']) host.fire(event, input, { key: 'Enter' })
  expect(host.updates.length).toBe(5)
  expect(vi.getTimerCount()).toBe(0)
  input.disabled = true
  host.fire('change', input)
  expect(host.updates.length).toBe(5)
  host.fire('input', new Input({}, new Element({ livecellModel: 'field:container' })))
  expect(vi.getTimerCount()).toBe(0)
})

it('节流时发送首个值与最后的尾值，不延长间隔', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:search', livecellThrottle: '100' })
  for (const [wait, value] of [
    [0, 'A'],
    [20, 'AB'],
    [30, 'ABC'],
  ] as const) {
    vi.advanceTimersByTime(wait)
    input.value = value
    host.fire('input', input)
  }
  expect(host.updates.map((update) => update[2])).toStrictEqual(['A'])
  vi.advanceTimersByTime(50)
  expect(host.updates.map((update) => update[2])).toStrictEqual(['A', 'ABC'])
  input.value = 'ABCD'
  host.fire('input', input)
  host.fire('click', new Element({ livecellClick: 'save' }))
  expect(host.calls[0]?.[4]).toStrictEqual([{ path: 'field:search', value: 'ABCD' }])
  vi.advanceTimersByTime(100)
  expect(host.updates.length).toBe(2)
})

it('断开连接、页面切换或 clear 之后丢弃待发的 model 任务', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  host.fire('input', input)
  input.isConnected = false
  vi.advanceTimersByTime(150)
  expect(host.updates.length).toBe(0)
  input.isConnected = true
  host.fire('input', input)
  host.page('page-b')
  host.fire('click', new Element({ livecellClick: 'save' }))
  expect(host.calls[0][4]).toStrictEqual([])
  host.fire('input', input)
  host.interactions.clear()
  vi.advanceTimersByTime(150)
  expect(host.updates.length).toBe(0)
  expect(vi.getTimerCount()).toBe(0)
})

it('因传输失败丢失的 live 更新随下一个命令批次带上', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  host.rejectUpdates(new Error('Livecell command timed out'))
  input.value = 'offline'
  host.fire('input', input)
  vi.advanceTimersByTime(150)
  await Promise.resolve()
  host.fire('click', new Element({ livecellClick: 'save' }))
  expect(host.calls[0]?.[4]).toStrictEqual([{ path: 'field:name', value: 'offline' }])
})

it('被服务端拒绝的 live 更新不随下一个命令批次重发', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  host.rejectUpdates(new KxedCommandError({ code: 'invalid', message: 'bad', operation_index: 0, target: 'field:name' }, [], 1))
  input.value = 'rejected'
  host.fire('input', input)
  vi.advanceTimersByTime(150)
  await Promise.resolve()
  host.fire('click', new Element({ livecellClick: 'save' }))
  expect(host.calls[0]?.[4]).toStrictEqual([])
})

it('IME 组词期间不发送半成品、不触发回车动作，结束后只提交一次最终值', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:query', livecellDebounce: '0', livecellOnKeydown: binding('search', { key: 'Enter', value: true }) })
  host.fire('compositionstart', input)
  input.value = 'zhong'
  host.fire('input', input, { isComposing: true })
  host.fire('keydown', input, { key: 'Enter', isComposing: true })
  host.fire('keydown', input, { key: 'Enter', keyCode: 229 })
  expect(host.updates.length).toBe(0)
  expect(host.calls.length).toBe(0)
  input.value = '中文'
  host.fire('compositionend', input)
  host.fire('input', input, { isComposing: false })
  await Promise.resolve()
  expect(host.updates.map((update) => update[2])).toStrictEqual(['中文'])
  input.value = '中文输入'
  host.fire('compositionend', input)
  await Promise.resolve()
  expect(host.updates.map((update) => update[2])).toStrictEqual(['中文', '中文输入'])
})

it('开始组词时取消待触发的 model 与输入动作计时器', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:query', livecellOnInput: binding('search', { debounce: 150, value: true }) })
  host.fire('input', input)
  host.fire('compositionstart', input)
  vi.advanceTimersByTime(150)
  expect(host.calls.length).toBe(0)
  input.value = '输入'
  host.fire('compositionend', input)
  host.interactions.clear()
  await Promise.resolve()
  vi.advanceTimersByTime(150)
  expect(host.calls.length).toBe(0)
})
