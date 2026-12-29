import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { bootBrowser, flush, makeRoot, manualTimers, remountResponse } from '#tests/remount-harness'

it('重挂载只在原根节点上补回缺失的页面 id，再应用 morph', async () => {
  const root = makeRoot('{}', [])
  delete root.dataset.livecellId
  const nested = { dataset: { livecellId: 'page-a' }, closest: () => root }
  const region = { id: 'changed', dataset: { livecellId: 'page-a' }, closest: () => root, contains: (node: unknown) => node === nested }
  root.querySelectorAll = (selector) => (selector === '[data-livecell-id]' ? [region, nested] : [])
  const { httpRequests, morphs } = bootBrowser(root)
  Object.assign(document, { getElementById: (id: string) => (id === region.id ? region : null) })
  const session = new PageSession(new KxedHooks())
  session.start()
  const settled = session.remount()
  await flush()
  const post = defined(
    httpRequests.find((entry) => entry.request.kind === 'remount'),
    '重挂载 POST',
  )
  post.resolve(remountResponse(post.request))
  expect(await settled).toBe(true)
  expect(morphs.length).toBe(1)
  expect(morphs[0]?.target).toBe(region)
  expect(region.id).toBe('lc-page-a')
  expect(root.id).toBe(undefined)
  expect(root.dataset.livecellPage).toBe('page-b')
})

it('重挂载必须替换掉前一个页面才算恢复成功', async () => {
  for (const effects of [[], [{ kind: 'morph', target: 'livecell-notifications', html: '1' }], [{ kind: 'morph', target: 'page-b', html: 'wrong page' }]]) {
    const root = makeRoot('{}', [])
    const { events, httpRequests, morphs } = bootBrowser(root)
    manualTimers()
    const session = new PageSession(new KxedHooks())
    session.start()
    const settled = session.remount()
    await flush()
    const post = defined(
      httpRequests.find((entry) => entry.request.kind === 'remount'),
      '重挂载 POST',
    )
    const response = await remountResponse(post.request).json()
    post.resolve({ ok: true, json: async () => ({ ...response, effects }) })
    expect(await settled).toBe(false)
    expect(morphs.length).toBe(0)
    expect(root.dataset.livecellPage).toBe('page-a')
    expect(root.dataset.livecellCsrf).toBe('csrf-a')
    expect(events.some((e) => e.type === 'livecell:remounted')).toBe(false)
  }
})

it('目标冲突或根节点过期时，重挂载在提交页面凭据前就拒绝', async () => {
  for (const mode of ['occupied', 'stale', 'replaced', 'missing', 'duplicate', 'no-region', 'nested-page']) {
    const root = makeRoot('{}', [])
    root.id = 'changed'
    const other = makeRoot('{}', [])
    if (mode === 'no-region' || mode === 'nested-page') delete root.dataset.livecellId
    if (mode === 'duplicate' || mode === 'nested-page') {
      other.closest = () => (mode === 'duplicate' ? root : other)
      root.querySelectorAll = (selector) => (selector === '[data-livecell-id]' ? [other] : [])
    }
    const { httpRequests, morphs } = bootBrowser(root)
    manualTimers()
    Object.assign(document, { getElementById: (id: string) => (id === 'lc-page-a' && mode === 'occupied' ? other : null) })
    const session = new PageSession(new KxedHooks())
    session.start()
    const settled = session.remount()
    await flush()
    const post = defined(
      httpRequests.find((entry) => entry.request.kind === 'remount'),
      '重挂载 POST',
    )
    if (mode === 'stale') root.dataset.livecellPage = 'page-c'
    if (mode === 'replaced' || mode === 'missing') {
      root.isConnected = false
      Object.assign(document, { querySelector: (selector: string) => (mode === 'replaced' && selector === '[data-livecell-page]' ? other : null) })
    }
    post.resolve(remountResponse(post.request))
    expect(await settled, mode).toBe(false)
    expect(morphs.length, mode).toBe(0)
    expect(root.id, mode).toBe('changed')
    expect(root.dataset.livecellConnection, mode).toBe('connection-a')
    expect(other.dataset.livecellConnection, mode).toBe('connection-a')
  }
})
