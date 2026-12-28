import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { CommandPump } from '../../src/client/command-pump.ts'
import { LivecellRemountError } from '../../src/client/errors.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

function harness() {
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.HTMLElement = class {}
  globalThis.window = { location: { href: 'http://example.test/a' }, addEventListener() {}, dispatchEvent: () => true, setTimeout: () => 1, clearTimeout() {} }
  const sent = []
  const failed = []
  const transports = {
    websocketReady: () => false,
    post: (message) => sent.push(message),
    cancelPost() {},
    capabilities: async () => ({ protocol: 1, transport: [], limits: {} }),
  }
  const state = { page: 'page-a', revision: 0, commandTransport: 'http', read: () => true }
  const pump = new CommandPump(
    new KxedHooks(),
    transports,
    state,
    (item, id) => ({ ...item, event_id: id || 'e' + sent.length }),
    (command, error) => failed.push({ command, error }),
  )
  return { pump, sent, failed }
}

const save = (kind = 'event') => ({ scope: 'page-a', target: 'save', payload: {}, kind, loading: null, replace: false, operation: 'batch', preferredTransport: 'post' })

test('a command queued while the page is remounting is rejected as not sent and reported to the failure notice', async () => {
  const { pump, sent, failed } = harness()
  pump.pauseForRemount()
  const command = save()
  await assert.rejects(pump.enqueue(command), (error) => error instanceof LivecellRemountError && error.sent === false)
  assert.equal(sent.length, 0, 'nothing reaches the server')
  assert.equal(failed.length, 1)
  assert.equal(failed[0].command, command)
  assert.ok(failed[0].error instanceof LivecellRemountError && failed[0].error.sent === false)
})

test('the remount command itself still goes out while the pump is paused for remount', () => {
  const { pump, sent, failed } = harness()
  pump.pauseForRemount()
  void pump.enqueue(save('remount')).catch(() => {})
  assert.equal(sent.length, 1)
  assert.deepEqual(failed, [])
})
