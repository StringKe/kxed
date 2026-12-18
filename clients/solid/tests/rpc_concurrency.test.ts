import { expect, it, vi } from 'vitest'
import { createRoot, createSignal, resolve } from 'solid-js'
import {
  buildSsrCallKey, clearClientDehydrationCache, createConnection, createRpcQuery, createSsrDehydrationStore, readSsrDehydration,
  type CallOptions, type RpcQueryOptions, type Transport,
} from '../src/index.js'

const transport: Transport = {
  async call() { return { ok: true } },
  async stream() { throw new Error('unused') },
}

it('并发 reconnect 调用共享同一次退避，成功和耗尽重试后都能重新探测', async () => {
  for (const callers of [2, 3, 8, 32]) {
    for (let failures = 0; failures <= 4; failures++) {
      let probes = 0
      const delays: number[] = []
      const connection = createConnection({
        transport,
        reconnect: { maxAttempts: 4, baseDelayMs: 10, maxDelayMs: 25 },
        sleep: async (ms) => { delays.push(ms) },
        syncClock: async () => {
          if (++probes <= failures) throw new Error('offline')
          return 12345
        },
      })
      const results = await Promise.all(Array.from({ length: callers }, () => connection.reconnect()))
      expect(results).toEqual(Array(callers).fill(failures < 4))
      expect(probes).toBe(Math.min(failures + 1, 4))
      expect(delays).toEqual([10, 20, 25].slice(0, failures))
      expect(connection.status()).toBe(failures < 4 ? 'connected' : 'disconnected')
      const previous = probes
      expect(await connection.reconnect()).toBe(true)
      expect(probes).toBe(previous + 1)
      connection.dispose()
    }
  }
})

it('多个查询仅首次消费 SSR 数据，身份、构建、过程或输入变化时重新请求', async () => {
  clearClientDehydrationCache()
  const context = {
    locale: 'zh-CN', fallbackLocale: 'en', tenant: 'tenant-a',
    viewer: { authenticated: true, id: 'user-1', roles: [] },
    flags: {}, traceId: 't', buildId: 'build-100', apiVersion: 1, plugins: {},
  }
  const name = 'feed.list'
  const input = { page: 1 }
  const calls = { [buildSsrCallKey(name, input)]: { items: ['from-ssr'] } }
  const document = {
    getElementById: (id: string) => id === '__KXED_DATA__' ? { textContent: JSON.stringify({ context, calls }) } : null,
  }
  for (const readers of [2, 3, 8, 32]) {
    const call = vi.fn(async (_name: string, _input: unknown, _opts: CallOptions) => ({ items: ['from-network'] }))
    const options = {
      name, input, transport: { ...transport, call }, dehydrationStore: readSsrDehydration(document)!,
      tenant: context.tenant, viewerId: context.viewer.id, buildId: context.buildId,
    }
    expect(options.dehydrationStore).not.toBeNull()
    type Options = RpcQueryOptions<typeof input, { items: string[] }>
    const query = (overrides: Partial<Options> = {}) => createRpcQuery({ ...options, ...overrides })
    const group = createRoot((dispose) => ({ dispose, queries: Array.from({ length: readers }, () => query()) }))
    const first = group.queries[0]!
    expect(first.data()).toEqual({ items: ['from-ssr'] })
    for (const next of group.queries.slice(1)) {
      expect(await resolve(() => next.data())).toEqual({ items: ['from-network'] })
    }
    expect(call).toHaveBeenCalledTimes(readers - 1)
    first.mutate({ items: ['mutated'] })
    expect(first.data()).toEqual({ items: ['mutated'] })
    expect(group.queries[1]!.data()).toEqual({ items: ['from-network'] })
    expect(await first.refetch()).toEqual({ items: ['from-network'] })
    expect(call).toHaveBeenCalledTimes(readers)
    expect(call.mock.calls[0]![2].serializedInput).toBe('{"page":1}')
    expect(first.data()).toEqual({ items: ['from-network'] })
    group.dispose()

    let expectedCalls = readers
    for (const change of [
      { tenant: 'tenant-b' }, { viewerId: 'user-2' }, { buildId: 'build-101' },
      { name: 'feed.search' }, { input: { page: 2 } },
    ]) {
      const isolated = createRoot((dispose) => ({
        dispose, query: query({ ...change, dehydrationStore: readSsrDehydration(document)! }),
      }))
      expect(await resolve(() => isolated.query.data())).toEqual({ items: ['from-network'] })
      expect(call).toHaveBeenCalledTimes(++expectedCalls)
      isolated.dispose()
    }
  }
})

for (const refetchFirst of [false, true]) {
  it(`同一查询切换输入后不会再次使用 SSR 快照（主动刷新=${refetchFirst}）`, async () => {
    const name = 'feed.list'
    for (let route = 0; route < 8; route++) {
      const pages = refetchFirst ? [1, 2] : [0, 1, 2]
      const initialCalls = Object.fromEntries(pages.map(page => [buildSsrCallKey(name, page), { page, from: 'ssr' }]))
      const requests: number[] = []
      const { query, change, dispose } = createRoot((dispose) => {
        const [page, change] = createSignal(0)
        const query = createRpcQuery({
          name, input: page, dehydrationStore: createSsrDehydrationStore({ initialCalls }),
          call: async (page: number) => {
            requests.push(page)
            return { page, from: 'network' }
          },
        })
        return { query, change, dispose }
      })
      const read = (page: number) => vi.waitFor(() => {
        const data = query.data()
        expect(data?.page).toBe(page)
        return data
      }, { interval: 1 })
      try {
        expect(await read(0)).toEqual({ page: 0, from: refetchFirst ? 'network' : 'ssr' })
        if (refetchFirst) expect(await query.refetch()).toEqual({ page: 0, from: 'network' })
        const expected = refetchFirst ? [0, 0] : []
        let page = 0
        for (const bit of [1, 2, 4]) {
          page = (page + (route & bit ? 2 : 1)) % 3
          change(page)
          expected.push(page)
          expect(await read(page)).toEqual({ page, from: 'network' })
          expect(requests).toEqual(expected)
        }
      } finally {
        dispose()
      }
    }
  })
}
