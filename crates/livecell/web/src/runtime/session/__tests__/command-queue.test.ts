import { expect, it } from 'vite-plus/test'
import { CommandQueue } from '../command-queue'
import { setCommandDirtySnapshots, takeCommandDirtySnapshots } from '../dirty-snapshots'
import type { ActiveCommand, Command, KxedResult, WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

type Snapshots = Parameters<typeof setCommandDirtySnapshots>[1]

function command(scope: string, target: string, value: string): Command {
  return { scope, target, payload: { value }, kind: 'event', loading: fake<HTMLInputElement>({ value }), replace: true, operation: 'update' }
}

const navigate = (target: string): Command => ({ scope: 'page-a', target, payload: {}, kind: 'navigate', loading: null, replace: true, operation: 'none' })

const sent = (pending: Command, eventId: string): ActiveCommand => ({ ...pending, eventId, outgoing: fake<WireMessage>({}), timer: 1, replayCount: 0, transport: 'websocket', sentAt: 0, busyRetries: 0 })

it('排队中的同目标更新合并成最新一条，旧页面的命令被丢弃', () => {
  const queue = new CommandQueue()
  const loading: [string, boolean][] = []
  const settled: string[] = []
  const waiter = (name: string) => ({ resolve: () => settled.push(name + ':resolved'), reject: () => settled.push(name + ':rejected') })
  const writeLoading = (target: HTMLElement | null, active: boolean) => loading.push([(target as HTMLInputElement).value, active])

  queue.enqueue(command('page-a', 'name', 'A'), waiter('first'), writeLoading)
  queue.enqueue(command('page-a', 'name', 'Alice'), waiter('latest'), writeLoading)
  const merged = defined(queue.next('page-a', () => expect.unreachable('当前页面的命令被丢弃')))

  expect(merged.payload.value).toBe('Alice')
  expect(merged.waiters?.length).toBe(2)
  expect(loading).toStrictEqual([
    ['A', true],
    ['A', false],
    ['Alice', true],
  ])

  const active = sent(merged, 'event-1')
  queue.activate(active)
  expect(queue.active()).toBe(active)
  expect(queue.has('event-1')).toBe(true)
  expect(queue.finish('event-1')).toBe(active)
  expect(queue.active()).toBe(null)

  queue.enqueue(command('page-a', 'city', 'Dubai'), waiter('stale'), writeLoading)
  expect(queue.next('page-b', (stale) => defined(stale.waiters).forEach((entry) => entry.reject(undefined)))).toBe(undefined)
  expect(settled).toStrictEqual(['stale:rejected'])
})

it('字段更新已发出又有新值时，已发出的标为过期，新值留在队列', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject() {} }
  const loading = () => {}
  queue.enqueue(command('page-a', 'name', 'A'), waiter, loading)
  const first = defined(queue.next('page-a', () => expect.unreachable('已发出的更新被丢弃')))
  const active = sent(first, 'update-1')
  queue.activate(active)
  queue.enqueue(command('page-a', 'name', 'Alice'), waiter, loading)

  expect(active.superseded).toBe(true)
  queue.finish('update-1')
  expect(queue.next('page-a', () => expect.unreachable('最新的更新被丢弃'))?.payload.value).toBe('Alice')
})

it('页面切换后保留最后一次导航', () => {
  const queue = new CommandQueue()
  const waiter = { resolve() {}, reject: () => expect.unreachable('最后一次导航被丢弃') }

  queue.enqueue(navigate('/b'), waiter, () => {})
  const first = defined(queue.next('page-a', () => expect.unreachable('第一次导航被丢弃')))
  queue.activate(sent(first, 'navigate-1'))
  queue.enqueue(navigate('/c'), waiter, () => {})
  queue.enqueue(navigate('/d'), waiter, () => {})
  queue.transition('page-a', 'page-b', () => expect.unreachable('排队的导航被丢弃'))
  queue.finish('navigate-1')

  const latest = queue.next('page-b', () => expect.unreachable('最后一次导航被丢弃'))
  expect(latest?.target).toBe('/d')
  expect(latest?.waiters?.length).toBe(2)
})

it('重复发起进行中的导航时并入已发出的命令', () => {
  const queue = new CommandQueue()
  const settled: string[] = []
  queue.enqueue(navigate('/b'), { resolve: () => settled.push('first'), reject() {} }, () => {})
  const first = defined(queue.next('page-a', () => expect.unreachable('导航被丢弃')))
  const active = sent(first, 'navigate-1')
  queue.activate(active)
  queue.enqueue(navigate('/b'), { resolve: () => settled.push('second'), reject() {} }, () => {})

  expect(active.waiters?.length).toBe(2)
  expect(queue.empty()).toBe(true)
  for (const waiter of defined(queue.finish('navigate-1')?.waiters)) waiter.resolve(fake<KxedResult>({}))
  expect(settled).toStrictEqual(['first', 'second'])
})

it('页面状态先于 morph 提交更新时，重复的导航仍并入已发出的命令', () => {
  const queue = new CommandQueue()
  const loading = () => {}
  queue.enqueue(navigate('/b'), { resolve() {}, reject() {} }, loading)
  const active = sent(defined(queue.next('page-a', () => expect.unreachable('导航被丢弃'))), 'navigate-1')
  queue.activate(active)
  queue.enqueue({ ...navigate('/b'), scope: 'page-b' }, { resolve() {}, reject() {} }, loading)

  expect(active.waiters?.length).toBe(2)
  expect(queue.empty()).toBe(true)
})

function coalesce(...updates: [string, Snapshots][]) {
  const queue = new CommandQueue()
  for (const [value, snapshots] of updates) {
    const update = command('page-a', 'field:body', value)
    setCommandDirtySnapshots(update, snapshots)
    queue.enqueue(update, { resolve() {}, reject() {} }, () => {})
  }
  const merged = defined(queue.next('page-a', () => expect.unreachable('合并后的命令被丢弃')))
  expect(queue.empty()).toBe(true)
  return { value: merged.payload.value, snapshots: takeCommandDirtySnapshots(merged) }
}

it('合并后的更新带上最新的脏快照版本', () => {
  const scope = fake<Element>({})
  const snapshot = (version: number) => [{ scope, path: 'field:body', version }]
  expect(coalesce(['one', snapshot(1)], ['two', snapshot(2)])).toStrictEqual({ value: 'two', snapshots: snapshot(2) })
})

it('后一次更新没有脏快照时，合并后清掉旧快照', () => {
  const scope = fake<Element>({})
  expect(coalesce(['one', [{ scope, path: 'field:body', version: 1 }]], ['two', undefined])).toStrictEqual({ value: 'two', snapshots: undefined })
})
