import { expect, it, vi } from 'vite-plus/test'
import { LivecellRemountError } from '#runtime/protocol/errors'
import { ResponseApply } from '../response-apply'
import type { CommandPump } from '../command-pump'
import type { KxedInteractions } from '../interactions'
import type { RemountController } from '../page-remount'
import type { LivecellPageState } from '../page-state'
import type { KxedEffects } from '#runtime/behavior/effects'
import { KxedHooks } from '#runtime/behavior/hooks'
import { fake } from '#tests/fake'
import { BrowserEvent } from '#tests/remount-harness'

// 只替换命令泵与重挂控制器：断言迟到信号对在途命令的处置。
function harness(inflight: { eventId: string; kind: string }) {
  vi.stubGlobal('window', { dispatchEvent: () => true })
  vi.stubGlobal('CustomEvent', BrowserEvent)
  const failed: { id: string; error: unknown }[] = []
  const remounts: boolean[] = []
  const pump = fake<CommandPump>({
    connection: { eventId: '' },
    pending: (id: string) => (id === inflight.eventId ? inflight : undefined),
    activeEventId: () => inflight.eventId,
    failActive: (id: string, error: unknown) => failed.push({ id, error }),
  })
  const remount = fake<RemountController>({ request: () => (remounts.push(true), Promise.resolve(true)) })
  const state = fake<LivecellPageState>({ page: 'page-a', revision: 3 })
  const apply = new ResponseApply(new KxedHooks(), state, fake<KxedEffects>({}), fake<KxedInteractions>({}), pump, remount, () => {})
  return { apply, failed, remounts }
}

const gone = (extra: object = {}) => ({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'gone' }], ...extra })
const lagged = { version: 1, page: 'page-a', revision: 3, returns: [], assets: [], effects: [], error: { code: 'topic_lagged', message: 'lagged', operation_index: 0, target: '$runtime' } }

it('不带 event_id 的迟到 remount 信号不处置在途的重挂载命令，留给它自己的回执', async () => {
  const { apply, failed, remounts } = harness({ eventId: 'r1', kind: 'remount' })
  await apply.receive(gone())
  expect(remounts.length).toBe(1)
  expect(failed).toStrictEqual([])
})

it('不带 event_id 的 remount 信号让在途的事件命令按已发送但未确认失败', async () => {
  const { apply, failed } = harness({ eventId: 'e1', kind: 'event' })
  await apply.receive(gone())
  expect(failed.length).toBe(1)
  expect(failed[0]?.id).toBe('e1')
  const error = failed[0]?.error
  expect(error instanceof LivecellRemountError && error.sent).toBeTruthy()
})

it('回带重挂载命令 event_id 的信号仍结束该命令', async () => {
  const { apply, failed } = harness({ eventId: 'r1', kind: 'remount' })
  await apply.receive(gone({ event_id: 'r1', returns: [] }))
  expect(failed.length).toBe(1)
  expect(failed[0]?.id).toBe('r1')
})

it('迟到的 topic_lagged 推送同样不让在途的重挂载命令失败', async () => {
  const { apply, failed } = harness({ eventId: 'r1', kind: 'remount' })
  await apply.receive({ ...lagged, event_id: 'late' })
  expect(failed).toStrictEqual([])
})
