import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { bootBrowser, flush, makeRoot, manualTimers, remountResponse } from './support/remount-harness.mjs'

test('remount restores a missing page id only on the original root before applying its morph', async () => {
  const root = makeRoot('{}', [])
  delete root.dataset.livecellId
  const nested = { dataset: { livecellId: 'page-a' }, closest: () => root }
  const region = { id: 'changed', dataset: { livecellId: 'page-a' }, closest: () => root, contains: (node) => node === nested }
  root.querySelectorAll = (selector) => (selector === '[data-livecell-id]' ? [region, nested] : [])
  const { httpRequests, morphs } = bootBrowser(root)
  document.getElementById = (id) => (id === region.id ? region : null)
  const session = new PageSession(new KxedHooks())
  session.start()
  const settled = session.remount()
  await flush()
  const post = httpRequests.find((entry) => entry.request.kind === 'remount')
  post.resolve(remountResponse(post.request))
  assert.equal(await settled, true)
  assert.equal(morphs.length, 1)
  assert.equal(morphs[0].target, region)
  assert.equal(region.id, 'lc-page-a')
  assert.equal(root.id, undefined)
  assert.equal(root.dataset.livecellPage, 'page-b')
})

test('a remount must replace the previous page before it can confirm recovery', async () => {
  for (const effects of [[], [{ kind: 'morph', target: 'livecell-notifications', html: '1' }], [{ kind: 'morph', target: 'page-b', html: 'wrong page' }]]) {
    const root = makeRoot('{}', [])
    const { events, httpRequests, morphs } = bootBrowser(root)
    manualTimers()
    const session = new PageSession(new KxedHooks())
    session.start()
    const settled = session.remount()
    await flush()
    const post = httpRequests.find((entry) => entry.request.kind === 'remount')
    const response = await remountResponse(post.request).json()
    post.resolve({ ok: true, json: async () => ({ ...response, effects }) })
    assert.equal(await settled, false)
    assert.equal(morphs.length, 0)
    assert.equal(root.dataset.livecellPage, 'page-a')
    assert.equal(root.dataset.livecellCsrf, 'csrf-a')
    assert.equal(
      events.some((e) => e.type === 'livecell:remounted'),
      false,
    )
  }
})

test('remount rejects a conflicting target or stale root before committing page credentials', async () => {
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
    document.getElementById = (id) => (id === 'lc-page-a' && mode === 'occupied' ? other : null)
    const session = new PageSession(new KxedHooks())
    session.start()
    const settled = session.remount()
    await flush()
    const post = httpRequests.find((entry) => entry.request.kind === 'remount')
    if (mode === 'stale') root.dataset.livecellPage = 'page-c'
    if (mode === 'replaced' || mode === 'missing') {
      root.isConnected = false
      document.querySelector = (selector) => (mode === 'replaced' && selector === '[data-livecell-page]' ? other : null)
    }
    post.resolve(remountResponse(post.request))
    assert.equal(await settled, false, mode)
    assert.equal(morphs.length, 0, mode)
    assert.equal(root.id, 'changed', mode)
    assert.equal(root.dataset.livecellConnection, 'connection-a', mode)
    assert.equal(other.dataset.livecellConnection, 'connection-a', mode)
  }
})
