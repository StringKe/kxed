import { createMemo, createResource, onCleanup, type Accessor } from 'solid-js'
import { isServer } from 'solid-js/web'
import { handleCommonRpcError, resolveMaybeAccessor, useRpc } from './rpc_context.js'
import {
  buildRpcCacheKey,
  buildSsrCallKey,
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
  readonly loading: Accessor<boolean>
  readonly error: Accessor<unknown>
  readonly cacheKey: Accessor<string>
  refetch: () => Promise<TOutput | null | undefined>
  mutate: (value: TOutput | undefined) => void
}

/** 声明式 RPC 查询 Hook：自动写入/复用 SSR 脱水缓存，并按 (tenant, viewer_id, build_id) 隔离缓存键。 */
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

  const enabled = createMemo(() =>
    options.enabled !== undefined ? resolveMaybeAccessor(options.enabled) : true,
  )

  const cacheKey = createMemo(() => {
    const scope = resolvedScope()
    return buildRpcCacheKey({
      name: options.name,
      input: resolvedInput(),
      tenant: scope.tenant,
      viewerId: scope.viewerId,
      buildId: scope.buildId,
    })
  })

  const source = createMemo(() => {
    if (!enabled()) return false as const
    return {
      key: cacheKey(),
      callKey: buildSsrCallKey(options.name, resolvedInput()),
      input: resolvedInput(),
      scope: resolvedScope(),
    }
  })

  let activeAbort: AbortController | null = null
  let hasConsumedDehydrated = false
  onCleanup(() => {
    activeAbort?.abort()
    activeAbort = null
  })

  const invokeCall = async (input: TInput, signal?: AbortSignal): Promise<TOutput> => {
    const callOptions: CallOptions = {
      signal,
      headers: options.headers,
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

  const [resource, { refetch, mutate }] = createResource(source, async (src) => {
    const allowHydrate = options.hydrate !== false

    if (!isServer && allowHydrate && !hasConsumedDehydrated && store && scopeMatches(src.scope, store.scope)) {
      const hit = store.get<TOutput>(src.key, src.callKey)
      if (hit.hit) {
        hasConsumedDehydrated = true
        return hit.value as TOutput
      }
    }

    activeAbort?.abort()
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null
    activeAbort = controller

    try {
      const result = await invokeCall(src.input, controller?.signal)
      if (isServer && allowHydrate && store && scopeMatches(src.scope, store.scope)) {
        store.set(src.key, result, src.callKey)
      }
      return result
    } catch (error) {
      handleCommonRpcError(error, rpcCtx)
      options.onError?.(error)
      throw error
    } finally {
      if (activeAbort === controller) {
        activeAbort = null
      }
    }
  })

  return {
    data: () => resource(),
    loading: () => resource.loading,
    error: () => resource.error,
    cacheKey,
    refetch: async () => {
      if (!enabled()) return undefined
      hasConsumedDehydrated = true
      const key = cacheKey()
      store?.delete(key, buildSsrCallKey(options.name, resolvedInput()))
      return await refetch()
    },
    mutate: (value) => {
      mutate(() => value)
    },
  }
}
