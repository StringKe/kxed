import { expect, it } from 'vite-plus/test'
import { TransportManager } from '../manager'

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

it('网络故障时 remount 立即失败，其他命令留给命令期限处理', async () => {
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
  expect(failures.map((failure) => failure.eventId)).toStrictEqual(['remount-1'])
  expect(failures[0].error instanceof TypeError).toBeTruthy()
})

for (const [name, cancel] of Object.entries({
  cancelPost: (manager) => manager.cancelPost('e1'),
  stop: (manager) => manager.stop(),
})) {
  it(`重试退避期间调用 ${name}，失败的命令不会重发`, async () => {
    bootWindow()
    const state = busyManager()
    const delivered = state.manager.post(message('e1'))
    await state.sleeping
    expect(state.attempts).toBe(1)
    cancel(state.manager)
    state.release()
    await delivered
    expect(state.attempts, '已取消的退避不得醒来后重发').toBe(1)
    expect(state.failures.length, '调用方已经结算了这条命令').toBe(0)
  })
}
