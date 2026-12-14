import { describe, expect, it, vi } from 'vitest'
import { createRoot, createSignal } from 'solid-js'
import { render } from 'solid-js/web'
import {
  ClientOnly,
  RpcError,
  RpcProvider,
  SsrContextProvider,
  buildRpcCacheKey,
  buildSsrCallKey,
  clearClientDehydrationCache,
  createRpcMutation,
  createRpcQuery,
  createRpcStream,
  createSsrDehydrationScript,
  createSsrDehydrationStore,
  escapeDehydratedJson,
  readSsrDehydration,
  type Frame,
  type KxedSsrContext,
  type Transport,
} from '../src/index.js'

function makeContext(overrides: Partial<KxedSsrContext> = {}): KxedSsrContext {
  return {
    locale: 'zh-CN',
    fallbackLocale: 'en',
    tenant: 'tenant-a',
    viewer: { authenticated: true, id: 'user-1', roles: ['member'] },
    flags: { beta: true },
    traceId: 'trace-1',
    buildId: 'build-100',
    apiVersion: 1,
    serverOnly: { csrfToken: 'secret-csrf', cspNonce: 'nonce-abc' },
    plugins: {},
    ...overrides,
  }
}

describe('SSR dehydration & isolation', () => {
  it('转义 XSS 危险字符并剥离 serverOnly 凭证', () => {
    const context = makeContext()
    const store = createSsrDehydrationStore({ context })
    const key = buildRpcCacheKey({
      name: 'note.get',
      input: { b: 2, a: 1 },
      tenant: 'tenant-a',
      viewerId: 'user-1',
      buildId: 'build-100',
    })
    store.set(key, { html: '</script><script>alert(1)</script>&\u2028\u2029' })

    const script = createSsrDehydrationScript(store, 'nonce-abc')
    expect(script).toContain('id="__KXED_DATA__"')
    expect(script).toContain('nonce="nonce-abc"')
    expect(script).not.toContain('</script><script>')
    expect(script).not.toContain('secret-csrf')
    expect(escapeDehydratedJson('<>&')).toBe('"\\u003c\\u003e\\u0026"')
  })

  it('createRpcQuery 复用脱水数据且按 tenant/viewer_id/build_id 严格隔离', async () => {
    clearClientDehydrationCache()
    const context = makeContext()
    const input = { page: 1 }
    const callKey = buildSsrCallKey('feed.list', input)

    const fakeDoc = {
      getElementById: (id: string) =>
        id === '__KXED_DATA__'
          ? {
              textContent: JSON.stringify({
                context: {
                  locale: context.locale,
                  fallbackLocale: context.fallbackLocale,
                  tenant: 'tenant-a',
                  viewer: { authenticated: true, id: 'user-1', roles: [] },
                  flags: {},
                  traceId: 't',
                  buildId: 'build-100',
                  apiVersion: 1,
                  plugins: {},
                },
                calls: { [callKey]: { items: ['from-ssr'] } },
              }),
            }
          : null,
    }
    const store = readSsrDehydration(fakeDoc)!
    expect(store).not.toBeNull()

    const callSpy = vi.fn(async () => ({ items: ['from-network'] }))
    const transport: Transport = {
      call: callSpy,
      async stream() {
        throw new Error('unused')
      },
    }

    // 1. 同一 (tenant, viewer_id, build_id) 多处水合共享脱水缓存，零重复发 RPC
    await new Promise<void>((resolve) => {
      createRoot((dispose) => {
        const q1 = createRpcQuery<{ page: number }, { items: string[] }>({
          name: 'feed.list',
          input,
          transport,
          dehydrationStore: store,
          tenant: 'tenant-a',
          viewerId: 'user-1',
          buildId: 'build-100',
        })
        const q2 = createRpcQuery<{ page: number }, { items: string[] }>({
          name: 'feed.list',
          input,
          transport,
          dehydrationStore: store,
          tenant: 'tenant-a',
          viewerId: 'user-1',
          buildId: 'build-100',
        })
        queueMicrotask(() => {
          setTimeout(async () => {
            expect(q1.data()).toEqual({ items: ['from-ssr'] })
            expect(q2.data()).toEqual({ items: ['from-ssr'] })
            expect(callSpy).toHaveBeenCalledTimes(0)
            await q1.refetch()
            expect(callSpy).toHaveBeenCalledTimes(1)
            expect(q1.data()).toEqual({ items: ['from-network'] })
            dispose()
            resolve()
          }, 10)
        })
      })
    })

    // 2. 切换租户 tenant-b 时严禁复用 tenant-a 的脱水数据，必须重新请求网络
    await new Promise<void>((resolve) => {
      createRoot((dispose) => {
        const query = createRpcQuery<{ page: number }, { items: string[] }>({
          name: 'feed.list',
          input,
          transport,
          dehydrationStore: store,
          tenant: 'tenant-b',
          viewerId: 'user-1',
          buildId: 'build-100',
        })
        setTimeout(() => {
          expect(callSpy).toHaveBeenCalledTimes(2)
          expect(query.data()).toEqual({ items: ['from-network'] })
          dispose()
          resolve()
        }, 15)
      })
    })
  })
})

describe('createRpcMutation & createRpcStream & ClientOnly', () => {
  it('createRpcMutation 发送幂等键并拦截 426 / 401', async () => {
    const onUpgradeRequired = vi.fn()
    const onAuthError = vi.fn()
    const seenHeaders: Array<Record<string, string> | undefined> = []

    const transport: Transport = {
      async call(name, _input, opts) {
        seenHeaders.push(opts.headers)
        if (name === 'upgrade.me') throw new RpcError(426, { error: 'rpc_upgrade_required', message: 'upgrade' })
        if (name === 'auth.me') throw new RpcError(401, { error: 'unauthenticated', message: 'denied' })
        return { ok: true }
      },
      async stream() {
        throw new Error('unused')
      },
    }

    await new Promise<void>((resolve) => {
      createRoot(async (dispose) => {
        let mutOk!: ReturnType<typeof createRpcMutation<{ n: number }, { ok: boolean }>>
        let mut426!: ReturnType<typeof createRpcMutation<void, void>>
        let mut401!: ReturnType<typeof createRpcMutation<void, void>>

        render(
          () => (
            <RpcProvider transport={transport} onUpgradeRequired={onUpgradeRequired} onAuthError={onAuthError}>
              {(() => {
                mutOk = createRpcMutation({ name: 'orders.create', idempotencyKey: 'idem-123' })
                mut426 = createRpcMutation({ name: 'upgrade.me' })
                mut401 = createRpcMutation({ name: 'auth.me' })
                return null
              })()}
            </RpcProvider>
          ),
          document.createElement('div'),
        )

        const res = await mutOk.mutateAsync({ n: 1 })
        expect(res).toEqual({ ok: true })
        expect(seenHeaders[0]?.['idempotency-key']).toBe('idem-123')

        await expect(mut426.mutateAsync()).rejects.toThrow()
        expect(onUpgradeRequired).toHaveBeenCalledTimes(1)

        await expect(mut401.mutateAsync()).rejects.toThrow()
        expect(onAuthError).toHaveBeenCalledTimes(1)

        dispose()
        resolve()
      })
    })
  })

  it('createRpcStream 在作用域清理（onCleanup）时自动 Abort 并取消底层流', async () => {
    let aborted = false
    let returned = false
    const transport: Transport = {
      async call() {
        return null
      },
      async stream(_name, _input, opts) {
        opts.signal?.addEventListener('abort', () => {
          aborted = true
        })
        let sent = false
        return {
          frames: {
            async next(): Promise<IteratorResult<Frame>> {
              if (!sent) {
                sent = true
                return { value: { kind: 'item', payload: 'tick-1', seq: 1 }, done: false }
              }
              return new Promise(() => {})
            },
            async return() {
              returned = true
              return { value: undefined, done: true }
            },
          },
        }
      },
    }

    const host = document.createElement('div')
    let streamHandle!: ReturnType<typeof createRpcStream<void, string>>
    const dispose = render(() => {
      const [enabled] = createSignal(true)
      streamHandle = createRpcStream({
        name: 'ticks.sub',
        transport,
        enabled,
      })
      return <ClientOnly fallback={<span>ssr</span>}><span>client</span></ClientOnly>
    }, host)

    await new Promise((r) => setTimeout(r, 15))
    expect(streamHandle.items()).toEqual(['tick-1'])
    expect(streamHandle.latest()).toBe('tick-1')
    expect(host.textContent).toBe('client')

    dispose()
    expect(aborted).toBe(true)
    expect(returned).toBe(true)
  })

  it('SsrContextProvider 与 ClientOnly 正确隔离', () => {
    const host = document.createElement('div')
    const ctx = makeContext()
    const dispose = render(
      () => (
        <SsrContextProvider context={ctx}>
          <ClientOnly fallback={<span>loading</span>}>
            {() => <span>hydrated</span>}
          </ClientOnly>
        </SsrContextProvider>
      ),
      host,
    )
    expect(host.textContent).toBe('hydrated')
    dispose()
  })
})
