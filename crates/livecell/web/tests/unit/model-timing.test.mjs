import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { KxedCommandError } from '../../src/client/errors.ts'
import { binding, Element, Input, setup } from './interaction-support.mjs'

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('live input debounces while blur change focus and enter can update immediately', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  input.value = 'A'
  host.fire('input', input)
  vi.advanceTimersByTime(100)
  input.value = 'AB'
  host.fire('input', input)
  vi.advanceTimersByTime(149)
  assert.equal(host.updates.length, 0)
  vi.advanceTimersByTime(1)
  assert.equal(host.updates[0][2], 'AB')
  input.dataset.livecellEvents = 'blur,focus,change,enter'
  for (const event of ['input', 'keyup']) host.fire(event, input, { key: 'Enter' })
  host.fire('keydown', input, { key: 'Escape' })
  assert.equal(host.updates.length, 1)
  for (const event of ['focusin', 'focusout', 'change', 'keydown']) host.fire(event, input, { key: 'Enter' })
  assert.equal(host.updates.length, 5)
  assert.equal(vi.getTimerCount(), 0)
  input.disabled = true
  host.fire('change', input)
  assert.equal(host.updates.length, 5)
  host.fire('input', new Input({}, new Element({ livecellModel: 'field:container' })))
  assert.equal(vi.getTimerCount(), 0)
})

test('throttle sends the leading value and latest trailing value without extending the interval', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:search', livecellThrottle: '100' })
  for (const [wait, value] of [
    [0, 'A'],
    [20, 'AB'],
    [30, 'ABC'],
  ]) {
    vi.advanceTimersByTime(wait)
    input.value = value
    host.fire('input', input)
  }
  assert.deepEqual(
    host.updates.map((update) => update[2]),
    ['A'],
  )
  vi.advanceTimersByTime(50)
  assert.deepEqual(
    host.updates.map((update) => update[2]),
    ['A', 'ABC'],
  )
  input.value = 'ABCD'
  host.fire('input', input)
  host.fire('click', new Element({ livecellClick: 'save' }))
  assert.deepEqual(host.calls[0][4], [{ path: 'field:search', value: 'ABCD' }])
  vi.advanceTimersByTime(100)
  assert.equal(host.updates.length, 2)
})

test('pending model work is discarded after disconnection page changes or clear', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  host.fire('input', input)
  input.isConnected = false
  vi.advanceTimersByTime(150)
  assert.equal(host.updates.length, 0)
  input.isConnected = true
  host.fire('input', input)
  host.page('page-b')
  host.fire('click', new Element({ livecellClick: 'save' }))
  assert.deepEqual(host.calls[0][4], [])
  host.fire('input', input)
  host.interactions.clear()
  vi.advanceTimersByTime(150)
  assert.equal(host.updates.length, 0)
  assert.equal(vi.getTimerCount(), 0)
})

test('a live update lost to a transport failure rides the next command batch', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  host.rejectUpdates(new Error('Livecell command timed out'))
  input.value = 'offline'
  host.fire('input', input)
  vi.advanceTimersByTime(150)
  await Promise.resolve()
  host.fire('click', new Element({ livecellClick: 'save' }))
  assert.deepEqual(host.calls[0][4], [{ path: 'field:name', value: 'offline' }])
})

test('a live update the server rejected is not resent with the next command batch', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name' })
  host.rejectUpdates(new KxedCommandError({ code: 'invalid', message: 'bad', operation_index: 0, target: 'field:name' }, [], 1))
  input.value = 'rejected'
  host.fire('input', input)
  vi.advanceTimersByTime(150)
  await Promise.resolve()
  host.fire('click', new Element({ livecellClick: 'save' }))
  assert.deepEqual(host.calls[0][4], [])
})

test('IME composition suppresses partial input and Enter actions and commits one final value', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:query', livecellDebounce: '0', livecellOnKeydown: binding('search', { key: 'Enter', value: true }) })
  host.fire('compositionstart', input)
  input.value = 'zhong'
  host.fire('input', input, { isComposing: true })
  host.fire('keydown', input, { key: 'Enter', isComposing: true })
  host.fire('keydown', input, { key: 'Enter', keyCode: 229 })
  assert.equal(host.updates.length, 0)
  assert.equal(host.calls.length, 0)
  input.value = '中文'
  host.fire('compositionend', input)
  host.fire('input', input, { isComposing: false })
  await Promise.resolve()
  assert.deepEqual(
    host.updates.map((update) => update[2]),
    ['中文'],
  )
  input.value = '中文输入'
  host.fire('compositionend', input)
  await Promise.resolve()
  assert.deepEqual(
    host.updates.map((update) => update[2]),
    ['中文', '中文输入'],
  )
})

test('starting composition cancels pending model and input action timers', async () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:query', livecellOnInput: binding('search', { debounce: 150, value: true }) })
  host.fire('input', input)
  host.fire('compositionstart', input)
  vi.advanceTimersByTime(150)
  assert.equal(host.calls.length, 0)
  input.value = '输入'
  host.fire('compositionend', input)
  host.interactions.clear()
  await Promise.resolve()
  vi.advanceTimersByTime(150)
  assert.equal(host.calls.length, 0)
})
