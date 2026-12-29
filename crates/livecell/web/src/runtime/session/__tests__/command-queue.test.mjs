import { expect, it } from 'vite-plus/test'
import { CommandQueue } from '../command-queue'
import { setCommandDirtySnapshots, takeCommandDirtySnapshots } from '../dirty-snapshots'

function command(scope, target, value) {
  return { scope, target, payload: { value }, kind: 'event', loading: { value }, replace: true, operation: 'update' }
}

it('排队中的同目标更新合并成最新一条，旧页面的命令被丢弃', () => {
  const queue = new CommandQueue()
  const loading = []
  const settled = []
  const waiter = (name) => ({ resolve: () => settled.push(name + ':resolved'), reject: () => settled.push(name + ':rejected') })
  const writeLoading = (target, active) => loading.push([target.value, active])

  queue.enqueue(command('page-a', 'name', 'A'), waiter('first'), writeLoading)
  queue.enqueue(command('page-a', 'name', 'Alice'), waiter('latest'), writeLoading)
  const merged = queue.next('page-a', () => expect.unreachable('当前页面的命令被丢弃'))

  expect(merged.payload.value).toBe('Alice')
  expect(merged.waiters.length).toBe(2)
  expect(loading).toStrictEqual([
    ['A', true],
    ['A', false],
    ['Alice', true],
  ])

  const active = { ...merged, eventId: 'event-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  expect(queue.active()).toBe(active)
  expect(queue.has('event-1')).toBe(true)
  expect(queue.finish('event-1')).toBe(active)
  expect(queue.active()).toBe(null)

  queue.enqueue(command('page-a', 'city', 'Dubai'), waiter('stale'), writeLoading)
  expect(queue.next('page-b', (stale) => stale.waiters.forEach((entry) => entry.reject()))).toBe(undefined)
  expect(settled).toStrictEqual(['stale:rejected'])
})

it('字段更新已发出又有新值时，已发出的标为过期，新值留在队列', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject() {} }
  const loading = () => {}
  queue.enqueue(command('page-a', 'name', 'A'), waiter, loading)
  const first = queue.next('page-a', () => expect.unreachable('已发出的更新被丢弃'))
  const active = { ...first, eventId: 'update-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  queue.enqueue(command('page-a', 'name', 'Alice'), waiter, loading)

  expect(active.superseded).toBe(true)
  queue.finish('update-1')
  expect(queue.next('page-a', () => expect.unreachable('最新的更新被丢弃')).payload.value).toBe('Alice')
})

it('页面切换后保留最后一次导航', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject: () => expect.unreachable('最后一次导航被丢弃') }
  const navigate = (target) => ({ scope: 'page-a', target, payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' })

  queue.enqueue(navigate('/b'), waiter, () => {})
  const first = queue.next('page-a', () => expect.unreachable('第一次导航被丢弃'))
  queue.activate({ ...first, eventId: 'navigate-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' })
  queue.enqueue(navigate('/c'), waiter, () => {})
  queue.enqueue(navigate('/d'), waiter, () => {})
  queue.transition('page-a', 'page-b', () => expect.unreachable('排队的导航被丢弃'))
  queue.finish('navigate-1')

  const latest = queue.next('page-b', () => expect.unreachable('最后一次导航被丢弃'))
  expect(latest.target).toBe('/d')
  expect(latest.waiters.length).toBe(2)
})

it('重复发起进行中的导航时并入已发出的命令', () => {
  const queue = new CommandQueue()
  const settled = []
  const navigate = { scope: 'page-a', target: '/b', payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' }
  queue.enqueue({ ...navigate }, { resolve: () => settled.push('first'), reject() {} }, () => {})
  const first = queue.next('page-a', () => expect.unreachable('导航被丢弃'))
  const active = { ...first, eventId: 'navigate-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  queue.enqueue({ ...navigate }, { resolve: () => settled.push('second'), reject() {} }, () => {})

  expect(active.waiters.length).toBe(2)
  expect(queue.empty()).toBe(true)
  for (const waiter of queue.finish('navigate-1').waiters) waiter.resolve()
  expect(settled).toStrictEqual(['first', 'second'])
})

it('页面状态先于 morph 提交更新时，重复的导航仍并入已发出的命令', () => {
  const queue = new CommandQueue()
  const loading = () => {}
  const first = { scope: 'page-a', target: '/b', payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' }
  queue.enqueue(first, { resolve() {}, reject() {} }, loading)
  const active = { ...queue.next('page-a', () => expect.unreachable('导航被丢弃')), eventId: 'navigate-1', outgoing: {}, timer: 1, replayCount: 0, transport: 'websocket' }
  queue.activate(active)
  queue.enqueue({ ...first, scope: 'page-b' }, { resolve() {}, reject() {} }, loading)

  expect(active.waiters.length).toBe(2)
  expect(queue.empty()).toBe(true)
})

function coalesce(...updates) {
  const queue = new CommandQueue()
  for (const [value, snapshots] of updates) {
    const update = command('page-a', 'field:body', value)
    setCommandDirtySnapshots(update, snapshots)
    queue.enqueue(update, { resolve() {}, reject() {} }, () => {})
  }
  const merged = queue.next('page-a', () => expect.unreachable('合并后的命令被丢弃'))
  expect(queue.empty()).toBe(true)
  return { value: merged.payload.value, snapshots: takeCommandDirtySnapshots(merged) }
}

it('合并后的更新带上最新的脏快照版本', () => {
  const scope = {}
  const snapshot = (version) => [{ scope, path: 'field:body', version }]
  expect(coalesce(['one', snapshot(1)], ['two', snapshot(2)])).toStrictEqual({ value: 'two', snapshots: snapshot(2) })
})

it('后一次更新没有脏快照时，合并后清掉旧快照', () => {
  const scope = {}
  expect(coalesce(['one', [{ scope, path: 'field:body', version: 1 }]], ['two', undefined])).toStrictEqual({ value: 'two', snapshots: undefined })
})
