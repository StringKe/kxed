import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { LivecellRemountError } from '../../src/client/errors.ts'
import { ResponseApply } from '../../src/client/response-apply.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { BrowserEvent } from './support/remount-harness.mjs'

// 只替换命令泵与重挂控制器：断言迟到信号对在途命令的处置。
function harness(inflight) {
  globalThis.window = { dispatchEvent: () => true }
  globalThis.CustomEvent = BrowserEvent
  const failed = []
  const remounts = []
  const pump = {
    connectEventId: '',
    pending: (id) => (id === inflight?.eventId ? inflight : undefined),
    activeEventId: () => inflight?.eventId ?? '',
    failActive: (id, error) => failed.push({ id, error }),
  }
  const remount = { request: () => (remounts.push(true), Promise.resolve(true)) }
  const state = { page: 'page-a', revision: 3 }
  const apply = new ResponseApply(new KxedHooks(), state, {}, {}, pump, remount, () => {})
  return { apply, failed, remounts }
}

const gone = (extra = {}) => ({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'gone' }], ...extra })
const lagged = { version: 1, page: 'page-a', revision: 3, returns: [], assets: [], effects: [], error: { code: 'topic_lagged', message: 'lagged', operation_index: 0, target: '$runtime' } }

test('a late remount signal without event_id leaves the in-flight remount command to its own receipt', async () => {
  const { apply, failed, remounts } = harness({ eventId: 'r1', kind: 'remount' })
  await apply.receive(gone())
  assert.equal(remounts.length, 1)
  assert.deepEqual(failed, [])
})

test('a remount signal without event_id fails an in-flight event command as sent but unconfirmed', async () => {
  const { apply, failed } = harness({ eventId: 'e1', kind: 'event' })
  await apply.receive(gone())
  assert.equal(failed.length, 1)
  assert.equal(failed[0].id, 'e1')
  assert.ok(failed[0].error instanceof LivecellRemountError && failed[0].error.sent === true)
})

test('a signal that echoes the remount command event_id still settles that command', async () => {
  const { apply, failed } = harness({ eventId: 'r1', kind: 'remount' })
  await apply.receive(gone({ event_id: 'r1', returns: [] }))
  assert.equal(failed.length, 1)
  assert.equal(failed[0].id, 'r1')
})

test('a late topic_lagged push does not fail the in-flight remount command either', async () => {
  const { apply, failed } = harness({ eventId: 'r1', kind: 'remount' })
  await apply.receive({ ...lagged, event_id: 'late' })
  assert.deepEqual(failed, [])
})
