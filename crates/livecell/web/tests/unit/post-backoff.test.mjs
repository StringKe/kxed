import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { TransportManager } from '../../src/transports/index.ts'

function bootWindow() {
  globalThis.document = { addEventListener() {}, visibilityState: 'visible' }
  globalThis.window = { location: { href: 'http://example.test/a' }, addEventListener() {}, setTimeout, clearTimeout }
  globalThis.WebSocket = class {
    constructor() {
      this.readyState = 0
    }
    addEventListener() {}
    close() {}
  }
}

function message(eventId) {
  return { version: 1, connection: 'c', page: 'page-a', csrf: 'x', revision: 0, event_id: eventId, kind: 'event', target: 'save', payload: {}, updates: [], calls: [] }
}

// 退避中的 sleep 由测试手动放行，醒来时是否重发只取决于期间有没有取消。
function busyManager() {
  const state = { attempts: 0, failures: [], release: null }
  let slept
  state.sleeping = new Promise((resolve) => {
    slept = resolve
  })
  globalThis.fetch = async () => {
    state.attempts += 1
    return { ok: false, status: 503, headers: new Headers({ 'retry-after': '1' }), json: async () => ({ error: 'busy' }) }
  }
  state.manager = new TransportManager(
    () => '/_livecell',
    () => {
      throw new Error('unreachable')
    },
    (eventId, error) => state.failures.push({ eventId, error }),
    { opened() {}, disconnected() {}, malformed() {}, exhausted() {} },
    () => 0,
    () =>
      new Promise((resolve) => {
        state.release = resolve
        slept()
      }),
  )
  return state
}

test('a network failure fails a remount at once but leaves other commands to the command deadline', async () => {
  bootWindow()
  const failures = []
  globalThis.fetch = async () => {
    throw new TypeError('Failed to fetch')
  }
  const manager = new TransportManager(
    () => '/_livecell',
    () => undefined,
    (eventId, error) => failures.push({ eventId, error }),
    { opened() {}, disconnected() {}, malformed() {}, exhausted() {} },
  )
  await manager.post({ ...message('remount-1'), kind: 'remount', target: '/a' })
  await manager.post(message('event-1'))
  assert.deepEqual(
    failures.map((failure) => failure.eventId),
    ['remount-1'],
  )
  assert.ok(failures[0].error instanceof TypeError)
})

for (const [name, cancel] of [
  ['cancelPost', (manager) => manager.cancelPost('e1')],
  ['stop', (manager) => manager.stop()],
]) {
  test(`${name} during a retry backoff keeps the failed command from being resent`, async () => {
    bootWindow()
    const state = busyManager()
    const delivered = state.manager.post(message('e1'))
    await state.sleeping
    assert.equal(state.attempts, 1)
    cancel(state.manager)
    state.release()
    await delivered
    assert.equal(state.attempts, 1, 'a cancelled backoff must not wake up and resend')
    assert.equal(state.failures.length, 0, 'the caller already settled the command')
  })
}
