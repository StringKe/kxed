import { affects, createMemo, createSignal, onCleanup, refresh, type Accessor } from 'solid-js'
import { isServer } from '@solidjs/web'
import { flushWrite } from './reactivity.js'
import { handleCommonRpcError, resolveMaybeAccessor, useRpc } from './rpc_context.js'
import {
  buildRpcCacheKey,
  canonicalJson,
  scopeMatches,
  useSsrContext,
  type RpcCacheScope,
  type SsrDehydrationStore,
} from './ssr.js'
import type { CallOptions, Transport } from './types.js'

export interface RpcQueryOptions<TInput, TOutput> {
  name: string
  input?: TInput | Accessor<TInput>
  transport?: Transport
  call?: (input: TInput, options: CallOptions) => Promise<TOutput>
  enabled?: boolean | Accessor<boolean>
  tenant?: string | Accessor<string | undefined>
  viewerId?: string | Accessor<string | undefined>
  buildId?: string | Accessor<string | undefined>
  headers?: Record<string, string>
  hydrate?: boolean
  dehydrationStore?: SsrDehydrationStore
  onError?: (error: unknown) => void
}

export interface RpcQueryResult<TOutput> {
  readonly data: Accessor<TOutput | undefined>
  readonly cacheKey: Accessor<string>
  refetch: () => Promise<TOutput | undefined>
  mutate: (value: TOutput | undefined) => void
}

/** 声明式 RPC 查询 Hook（Solid 2.0 异步衍生信号）：自然接入 <Loading>/<Errored>/isPending，复用 SSR 脱水缓存。 */
export function createRpcQuery<TInput = void, TOutput = unknown>(
  options: RpcQueryOptions<TInput, TOutput>,
): RpcQueryResult<TOutput> {
  const rpcCtx = useRpc()
  const ssrCtx = useSsrContext()
  const store = options.dehydrationStore ?? ssrCtx?.store

  const resolvedScope = createMemo<RpcCacheScope>(() => {
    const ctxScope = rpcCtx?.scope ? resolveMaybeAccessor(rpcCtx.scope) : undefined
    return {
      tenant:
        options.tenant !== undefined
          ? resolveMaybeAccessor(options.tenant)
          : (ctxScope?.tenant ?? ssrCtx?.context?.tenant ?? store?.scope.tenant),
      viewerId:
        options.viewerId !== undefined
          ? resolveMaybeAccessor(options.viewerId)
          : (ctxScope?.viewerId ?? ssrCtx?.context?.viewer?.id ?? store?.scope.viewerId),
      buildId:
        options.buildId !== undefined
          ? resolveMaybeAccessor(options.buildId)
          : (ctxScope?.buildId ?? ssrCtx?.context?.buildId ?? store?.scope.buildId),
    }
  })

  const resolvedInput = createMemo(() =>
    options.input !== undefined ? resolveMaybeAccessor(options.input) : (undefined as TInput),
  )

  const canonicalInput = createMemo(() => canonicalJson(resolvedInput()))

  const enabled = createMemo(() =>
    options.enabled !== undefined ? resolveMaybeAccessor(options.enabled) : true,
  )

  const callKey = createMemo(() => `${options.name}:${canonicalInput()}`)

  const cacheKey = createMemo(() => {
    const scope = resolvedScope()
    return buildRpcCacheKey({
      name: options.name,
      serializedInput: canonicalInput(),
      tenant: scope.tenant,
      viewerId: scope.viewerId,
      buildId: scope.buildId,
    })
  })

  let hasConsumedDehydrated = false

  const invokeCall = async (
    input: TInput,
    serializedInput: string,
    signal?: AbortSignal,
  ): Promise<TOutput> => {
    const callOptions: CallOptions = {
      signal,
      headers: options.headers,
      serializedInput,
    }
    if (options.call) {
      return options.call(input, callOptions)
    }
    const transport = options.transport ?? rpcCtx?.transport
    if (!transport) {
      throw new Error(`createRpcQuery("${options.name}") requires transport or call`)
    }
    return (await transport.call(options.name, input, callOptions)) as TOutput
  }

  const [data, setData] = createSignal<TOutput | undefined>(() => {
    if (!enabled()) return undefined

    const scope = resolvedScope()
    const input = resolvedInput()
    const serialized = canonicalInput()
    const key = cacheKey()
    const currentCallKey = callKey()
    const allowHydrate = options.hydrate !== false

    if (
      !isServer &&
      allowHydrate &&
      !hasConsumedDehydrated &&
      store &&
      scopeMatches(scope, store.scope)
    ) {
      // consume 而非 get：客户端 store 是页面级单例，重新挂载的同名查询必须重新请求。
      const hit = store.consume<TOutput>(key, currentCallKey)
      if (hit.hit) {
        hasConsumedDehydrated = true
        return hit.value as TOutput
      }
    }

    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null
    onCleanup(() => {
      controller?.abort()
    })

    return invokeCall(input, serialized, controller?.signal).then(
      (result) => {
        if (isServer && allowHydrate && store && scopeMatches(scope, store.scope)) {
          store.set(key, result, currentCallKey)
        }
        return result
      },
      (error) => {
        if (!controller?.signal.aborted) {
          handleCommonRpcError(error, rpcCtx)
          options.onError?.(error)
        }
        throw error
      },
    )
  })

  return {
    data,
    cacheKey,
    refetch: async () => {
      if (!enabled()) return undefined
      hasConsumedDehydrated = true
      store?.delete(cacheKey(), callKey())
      affects(data)
      return await refresh(data)
    },
    mutate: (value) => {
      flushWrite(() => setData(() => value))
    },
  }
}
