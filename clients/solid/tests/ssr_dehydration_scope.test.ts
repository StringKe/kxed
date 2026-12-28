import { describe, expect, it } from 'vitest'
import { buildRpcCacheKey, buildSsrCallKey, createSsrDehydrationStore, type KxedSsrContext } from '../src/index.js'

const context: KxedSsrContext = {
  locale: 'zh-CN',
  fallbackLocale: 'en',
  tenant: 'tenant-a',
  viewer: { authenticated: true, id: 'user-1', roles: ['member'] },
  flags: {},
  traceId: 'trace-f20',
  buildId: 'build-100',
  apiVersion: 1,
  serverOnly: {},
  plugins: {},
}

describe('createSsrDehydrationStore single scoped key', () => {
  it('仅保留单一作用域键，同一首屏结果最多消费一次', () => {
    const store = createSsrDehydrationStore({ context })
    const scopedKey = buildRpcCacheKey({
      name: 'feed.list',
      input: { page: 1 },
      tenant: context.tenant,
      viewerId: context.viewer?.id,
      buildId: context.buildId,
    })
    store.set(scopedKey, { items: ['once'] })

    const snapshot = store.snapshot()
    expect(snapshot.queries).toEqual({ [scopedKey]: { items: ['once'] } })
    expect(snapshot.calls).toBeUndefined()

    const restored = createSsrDehydrationStore({
      scope: snapshot.scope,
      initialQueries: snapshot.queries,
      initialCalls: { [buildSsrCallKey('feed.list', { page: 1 })]: { items: ['once'] } },
    })
    const hits = [0, 1, 2].map(() => restored.consume(scopedKey).hit)
    expect(hits).toEqual([true, false, false])
  })
})
