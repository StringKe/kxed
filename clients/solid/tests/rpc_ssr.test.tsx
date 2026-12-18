import { describe, expect, it, vi } from 'vitest'
import { Errored, Loading, createRoot, createSignal, flush, isPending, resolve } from 'solid-js'
import { render } from '@solidjs/web'
import {
  ClientOnly,
  RpcError,
  RpcProvider,
  SsrContextProvider,
  buildRpcCacheKey,
  buildSsrCallKey,
  canonicalJson,
  clearClientDehydrationCache,
  createRpcMutation,
  createRpcQuery,
  createRpcStream,
  createSsrDehydrationScript,
  createSsrDehydrationStore,
  createSsrHostTransport,
  escapeDehydratedJson,
  readSsrDehydration,
  useSsrContext,
  type CallOptions,
  type Frame,
  type KxedSsrContext,
  type SsrContextValue,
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

describe('SSR dehydration, codec & host transport', () => {
  it('转义 XSS 危险字符、规范化 JSON 快路径并剥离 serverOnly 凭证', () => {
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
    expect(escapeDehydratedJson('<>&\u2028\u2029')).toBe('"\\u003c\\u003e\\u0026\\u2028\\u2029"')

    expect(canonicalJson(undefined)).toBe('null')
    expect(canonicalJson(null)).toBe('null')
    expect(canonicalJson(true)).toBe('true')
    expect(canonicalJson(false)).toBe('false')
    expect(canonicalJson(42)).toBe('42')
    expect(canonicalJson(Number.NaN)).toBe('null')
    expect(canonicalJson('hi')).toBe('"hi"')
    expect(canonicalJson({ a: 1, b: [1, { z: 2, y: 1 }] })).toBe('{"a":1,"b":[1,{"y":1,"z":2}]}')
    expect(canonicalJson({ b: 2, a: 1, drop: undefined })).toBe('{"a":1,"b":2}')
    expect(canonicalJson({ b2: 'b', a10: 'a' })).toBe('{"a10":"a","b2":"b"}')
    expect(canonicalJson([1, undefined, { c: undefined, b: 1, a: 2 }])).toBe('[1,null,{"a":2,"b":1}]')
    expect(canonicalJson(Symbol('s'))).toBe('null')
    expect(canonicalJson(() => 1)).toBe('null')
    expect(canonicalJson({ toJSON: () => undefined })).toBe('null')
    expect(createSsrDehydrationScript(store, 'n"1<>&')).toContain('nonce="n&quot;1&lt;&gt;&amp;"')
  })

  it('createSsrHostTransport 复用 serializedInput，空输入/空头传空串并解析错误体', async () => {
    const calls: Array<{ name: string; inputJson: string; metaJson: string }> = []
    const transport = createSsrHostTransport(async (name, inputJson, metaJson) => {
      calls.push({ name, inputJson, metaJson })
      if (name === 'fail.auth') {
        throw JSON.stringify({ status: 401, error: 'unauthenticated', message: 'login required' })
      }
      return JSON.stringify({ ok: true, name })
    })

    const resEmpty = await transport.call('ping.empty', undefined, {})
    expect(resEmpty).toEqual({ ok: true, name: 'ping.empty' })
    expect(calls[0]).toEqual({ name: 'ping.empty', inputJson: '', metaJson: '' })

    const resReuse = await transport.call(
      'feed.list',
      { b: 2, a: 1 },
      { serializedInput: '{"a":1,"b":2}', headers: {} },
    )
    expect(resReuse).toEqual({ ok: true, name: 'feed.list' })
    expect(calls[1]).toEqual({ name: 'feed.list', inputJson: '{"a":1,"b":2}', metaJson: '' })

    await transport.call(
      'orders.create',
      { id: 1 },
      { headers: { 'idempotency-key': 'idem-1', 'x-api-version': '2' } },
    )
    expect(calls[2]?.inputJson).toBe('{"id":1}')
    expect(JSON.parse(calls[2]!.metaJson)).toMatchObject({
      idempotencyKey: 'idem-1',
      apiVersion: 2,
      headers: { 'idempotency-key': 'idem-1', 'x-api-version': '2' },
    })

    await expect(transport.call('fail.auth', undefined, {})).rejects.toSatisfy(
      (err: unknown) => err instanceof RpcError && err.status === 401 && err.code === 'unauthenticated',
    )
  })

  it('createRpcQuery 同步命中脱水缓存、按范围隔离且只序列化一次 input', async () => {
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

    const seenOpts: CallOptions[] = []
    const callSpy = vi.fn(async (_name: string, _input: unknown, opts: CallOptions) => {
      seenOpts.push(opts)
      return { items: ['from-network'] }
    })
    const transport: Transport = {
      call: callSpy,
      async stream() {
        throw new Error('unused')
      },
    }

    // 1. 首次水合同步命中脱水缓存，零发 RPC；脱水数据只消费一次
    const hydrated = createRoot((dispose) => ({
      dispose,
      q1: createRpcQuery<{ page: number }, { items: string[] }>({
        name: 'feed.list',
        input,
        transport,
        dehydrationStore: store,
        tenant: 'tenant-a',
        viewerId: 'user-1',
        buildId: 'build-100',
      }),
    }))

    expect(hydrated.q1.data()).toEqual({ items: ['from-ssr'] })
    expect(callSpy).toHaveBeenCalledTimes(0)

    hydrated.q1.mutate({ items: ['mutated'] })
    expect(hydrated.q1.data()).toEqual({ items: ['mutated'] })

    const refreshed = await hydrated.q1.refetch()
    expect(refreshed).toEqual({ items: ['from-network'] })
    expect(callSpy).toHaveBeenCalledTimes(1)
    expect(seenOpts[0]?.serializedInput).toBe('{"page":1}')
    expect(hydrated.q1.data()).toEqual({ items: ['from-network'] })
    hydrated.dispose()

    // 1b. 重新挂载的同名同参查询不得再读到首屏脱水数据（页面级 store 不过期）
    clearClientDehydrationCache()
    const store2 = readSsrDehydration(fakeDoc)!
    const mount = () =>
      createRoot((dispose) => ({
        dispose,
        q: createRpcQuery<{ page: number }, { items: string[] }>({
          name: 'feed.list',
          input,
          transport,
          dehydrationStore: store2,
          tenant: 'tenant-a',
          viewerId: 'user-1',
          buildId: 'build-100',
        }),
      }))
    const first = mount()
    expect(first.q.data()).toEqual({ items: ['from-ssr'] })
    first.dispose()
    const callsBefore = callSpy.mock.calls.length
    const second = mount()
    expect(await resolve(() => second.q.data())).toEqual({ items: ['from-network'] })
    expect(callSpy).toHaveBeenCalledTimes(callsBefore + 1)
    second.dispose()

    // 2. 切换租户 tenant-b 时严禁复用 tenant-a 的脱水数据，必须重新请求网络
    const isolated = createRoot((dispose) => ({
      dispose,
      query: createRpcQuery<{ page: number }, { items: string[] }>({
        name: 'feed.list',
        input,
        transport,
        dehydrationStore: store,
        tenant: 'tenant-b',
        viewerId: 'user-1',
        buildId: 'build-100',
      }),
    }))
    const value = await resolve(() => isolated.query.data())
    expect(callSpy).toHaveBeenCalledTimes(3)
    expect(value).toEqual({ items: ['from-network'] })
    isolated.dispose()
  })

  it('createRpcQuery Scheme B 自然接入 <Loading>、<Errored>、isPending 与 enabled=false', async () => {
    let releaseFirst!: (v: { msg: string }) => void
    let releaseSecond!: (v: { msg: string }) => void
    let callCount = 0

    const transport: Transport = {
      call: async (name) => {
        callCount += 1
        if (name === 'boom.rpc') {
          throw new RpcError(500, { error: 'boom', message: 'server exploded' })
        }
        return new Promise((res) => {
          if (callCount === 1) releaseFirst = res
          else releaseSecond = res
        })
      },
      async stream() {
        throw new Error('unused')
      },
    }

    const host = document.createElement('div')
    document.body.appendChild(host)
    const [page, setPage] = createSignal(1)
    let queryHandle!: ReturnType<typeof createRpcQuery<{ page: number }, { msg: string }>>
    let disabledHandle!: ReturnType<typeof createRpcQuery<void, { msg: string }>>

    const dispose = render(() => {
      queryHandle = createRpcQuery({ name: 'feed.page', input: () => ({ page: page() }), transport })
      disabledHandle = createRpcQuery({ name: 'feed.off', enabled: false, transport })
      return (
        <Loading fallback={<span class="loader">loading</span>}>
          <span class="content">
            {isPending(() => queryHandle.data()) ? 'updating:' : 'ready:'}
            {queryHandle.data()?.msg}
          </span>
        </Loading>
      )
    }, host)

    expect(disabledHandle.data()).toBeUndefined()
    expect(host.querySelector('.loader')?.textContent).toBe('loading')

    releaseFirst({ msg: 'p1' })
    await new Promise((r) => setTimeout(r, 0))
    expect(host.querySelector('.content')?.textContent).toBe('ready:p1')

    setPage(2)
    flush()
    expect(host.querySelector('.content')?.textContent).toBe('updating:p1')

    releaseSecond({ msg: 'p2' })
    await new Promise((r) => setTimeout(r, 0))
    expect(host.querySelector('.content')?.textContent).toBe('ready:p2')
    dispose()

    // <Errored> 边界自然捕获失败查询
    const errHost = document.createElement('div')
    const onError = vi.fn()
    const disposeErr = render(() => {
      const broken = createRpcQuery<void, { ok: boolean }>({ name: 'boom.rpc', transport, onError })
      return (
        <Errored fallback={(err) => <span class="err">{String((err() as Error).message)}</span>}>
          <Loading fallback={<span>loading</span>}>
            <span>{broken.data()?.ok ? 'ok' : ''}</span>
          </Loading>
        </Errored>
      )
    }, errHost)

    await new Promise((r) => setTimeout(r, 10))
    expect(onError).toHaveBeenCalledTimes(1)
    expect(errHost.querySelector('.err')?.textContent).toContain('server exploded')
    disposeErr()
    host.remove()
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

    let mutOk!: ReturnType<typeof createRpcMutation<{ n: number }, { ok: boolean }>>
    let mut426!: ReturnType<typeof createRpcMutation<void, void>>
    let mut401!: ReturnType<typeof createRpcMutation<void, void>>

    const Probe = () => {
      mutOk = createRpcMutation({ name: 'orders.create', idempotencyKey: 'idem-123' })
      mut426 = createRpcMutation({ name: 'upgrade.me' })
      mut401 = createRpcMutation({ name: 'auth.me' })
      return null
    }

    const unmount = render(
      () => (
        <RpcProvider transport={transport} onUpgradeRequired={onUpgradeRequired} onAuthError={onAuthError}>
          <Probe />
        </RpcProvider>
      ),
      document.createElement('div'),
    )

    const res = await mutOk.mutateAsync({ n: 1 })
    expect(res).toEqual({ ok: true })
    expect(mutOk.data()).toEqual({ ok: true })
    expect(seenHeaders[0]?.['idempotency-key']).toBe('idem-123')

    await expect(mut426.mutateAsync()).rejects.toThrow()
    expect(onUpgradeRequired).toHaveBeenCalledTimes(1)

    await expect(mut401.mutateAsync()).rejects.toThrow()
    expect(onAuthError).toHaveBeenCalledTimes(1)

    unmount()
  })

  it('createRpcStream 输入变化后重新订阅并清空旧输入的条目', async () => {
    const host = document.createElement('div')
    const [room, setRoom] = createSignal('A')
    let handle!: ReturnType<typeof createRpcStream<string, string>>
    const dispose = render(() => {
      handle = createRpcStream<string, string>({
        name: 'room.sub',
        input: room,
        stream: async function* (input, opts) {
          yield `${input}-1`
          await new Promise<void>((resolveWait) =>
            opts.signal?.addEventListener('abort', () => resolveWait()),
          )
        },
      })
      return null
    }, host)
    await vi.waitFor(() => expect(handle.items()).toEqual(['A-1']))
    setRoom('B')
    await vi.waitFor(() => expect(handle.items()).toEqual(['B-1']))
    dispose()
  })

  it('createRpcStream 在作用域清理时自动 Abort 并取消底层流', async () => {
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

  it('SsrContextProvider 省略 store 时不分配冗余脱水缓存且 ClientOnly 正常渲染', () => {
    const host = document.createElement('div')
    const ctx = makeContext()
    let seenSsr: SsrContextValue | undefined
    const Probe = () => {
      seenSsr = useSsrContext()
      return (
        <ClientOnly fallback={<span>loading</span>}>
          {() => <span>hydrated</span>}
        </ClientOnly>
      )
    }
    const dispose = render(
      () => (
        <SsrContextProvider context={ctx}>
          <Probe />
        </SsrContextProvider>
      ),
      host,
    )
    expect(seenSsr?.context?.tenant).toBe('tenant-a')
    expect(seenSsr?.store).toBeUndefined()
    expect(host.textContent).toBe('hydrated')
    dispose()
  })

  it('ClientOnly 挂载后只创建一次非函数子组件', () => {
    const host = document.createElement('div')
    let created = 0
    const Child = () => {
      created += 1
      return <span>child</span>
    }
    const dispose = render(
      () => (
        <ClientOnly fallback={<span>loading</span>}>
          <Child />
        </ClientOnly>
      ),
      host,
    )
    expect(host.textContent).toBe('child')
    expect(created).toBe(1)
    dispose()
  })
})
