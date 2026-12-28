import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { CommandQueue } from '../../src/client/command-queue.ts'
import { getCommandDirtySnapshots, setCommandDirtySnapshots } from '../../src/client/dirty-snapshots.ts'

function command(scope, target, value) {
  return { scope, target, payload: { value }, kind: 'event', loading: { value }, replace: true, operation: 'update' }
}

test('command queue coalesces queued updates and rejects stale page work', () => {
  const queue = new CommandQueue()
  const loading = []
  const settled = []
  const waiter = (name) => ({ resolve: () => settled.push(name + ':resolved'), reject: () => settled.push(name + ':rejected') })
  const writeLoading = (target, active) => loading.push([target.value, active])

  queue.enqueue(command('page-a', 'name', 'A'), waiter('first'), writeLoading)
  queue.enqueue(command('page-a', 'name', 'Alice'), waiter('latest'), writeLoading)
  const merged = queue.next('page-a', () => assert.fail('current page command was discarded'))

  assert.equal(merged.payload.value, 'Alice')
  assert.equal(merged.waiters.length, 2)
  assert.deepEqual(loading, [
    ['A', true],
    ['A', false],
    ['Alice', true],
  ])

  const active = { ...merged, eventId: 'event-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  assert.equal(queue.active(), active)
  assert.equal(queue.has('event-1'), true)
  assert.equal(queue.finish('event-1'), active)
  assert.equal(queue.active(), null)

  queue.enqueue(command('page-a', 'city', 'Dubai'), waiter('stale'), writeLoading)
  assert.equal(
    queue.next('page-b', (stale) => stale.waiters.forEach((entry) => entry.reject())),
    undefined,
  )
  assert.deepEqual(settled, ['stale:rejected'])
})

test('active model update is marked stale while its latest replacement stays queued', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject() {} }
  const loading = () => {}
  queue.enqueue(command('page-a', 'name', 'A'), waiter, loading)
  const first = queue.next('page-a', () => assert.fail('active update discarded'))
  const active = { ...first, eventId: 'update-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  queue.enqueue(command('page-a', 'name', 'Alice'), waiter, loading)

  assert.equal(active.superseded, true)
  queue.finish('update-1')
  assert.equal(queue.next('page-a', () => assert.fail('latest update discarded')).payload.value, 'Alice')
})

test('latest navigation survives the page transition lane', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject: () => assert.fail('latest navigation was discarded') }
  const navigate = (target) => ({ scope: 'page-a', target, payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' })

  queue.enqueue(navigate('/b'), waiter, () => {})
  const first = queue.next('page-a', () => assert.fail('first navigation was discarded'))
  queue.activate({ ...first, eventId: 'navigate-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' })
  queue.enqueue(navigate('/c'), waiter, () => {})
  queue.enqueue(navigate('/d'), waiter, () => {})
  queue.transition('page-a', 'page-b', () => assert.fail('queued navigation was discarded'))
  queue.finish('navigate-1')

  const latest = queue.next('page-b', () => assert.fail('latest navigation was discarded'))
  assert.equal(latest.target, '/d')
  assert.equal(latest.waiters.length, 2)
})

test('repeated active navigation joins the in-flight command', () => {
  const queue = new CommandQueue()
  const settled = []
  const navigate = { scope: 'page-a', target: '/b', payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' }
  queue.enqueue({ ...navigate }, { resolve: () => settled.push('first'), reject() {} }, () => {})
  const first = queue.next('page-a', () => assert.fail('navigation was discarded'))
  const active = { ...first, eventId: 'navigate-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  queue.enqueue({ ...navigate }, { resolve: () => settled.push('second'), reject() {} }, () => {})

  assert.equal(active.waiters.length, 2)
  assert.equal(queue.empty(), true)
  for (const waiter of queue.finish('navigate-1').waiters) waiter.resolve()
  assert.deepEqual(settled, ['first', 'second'])
})

test('repeated navigation joins while page state advances before morph commit', () => {
  const queue = new CommandQueue()
  const loading = () => {}
  const first = { scope: 'page-a', target: '/b', payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' }
  queue.enqueue(first, { resolve() {}, reject() {} }, loading)
  const active = { ...queue.next('page-a', () => assert.fail('navigation was discarded')), eventId: 'navigate-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  queue.enqueue({ ...first, scope: 'page-b' }, { resolve() {}, reject() {} }, loading)

  assert.equal(active.waiters.length, 2)
  assert.equal(queue.empty(), true)
})

test('coalesced update inherits the latest dirty snapshot version and clears stale ones', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject() {} }
  const loading = () => {}
  const scope = {}
  const first = command('page-a', 'field:body', 'one')
  const second = command('page-a', 'field:body', 'two')
  const staleExplicit = command('page-a', 'field:body', 'one')
  setCommandDirtySnapshots(first, [{ scope, path: 'field:body', version: 1 }])
  setCommandDirtySnapshots(second, [{ scope, path: 'field:body', version: 2 }])

  queue.enqueue(first, waiter, loading)
  queue.enqueue(second, waiter, loading)
  assert.deepEqual(getCommandDirtySnapshots(first), [{ scope, path: 'field:body', version: 2 }])

  queue.enqueue(staleExplicit, waiter, loading)
  assert.equal(getCommandDirtySnapshots(first), undefined)
  const merged = queue.next('page-a', () => assert.fail('merged command was discarded'))
  assert.equal(merged.payload.value, 'one')
  assert.equal(getCommandDirtySnapshots(merged), undefined)
})
