import { createSignal, onCleanup, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'
import { handleCommonRpcError, useRpc } from './rpc_context.js'
import type { CallOptions, Transport } from './types.js'

export interface RpcMutationOptions<TInput, TOutput> {
  name: string
  transport?: Transport
  call?: (input: TInput, options: CallOptions) => Promise<TOutput>
  idempotencyKey?: string | (() => string)
  headers?: Record<string, string>
  abortOnCleanup?: boolean
  onSuccess?: (data: TOutput, input: TInput) => void | Promise<void>
  onError?: (error: unknown, input: TInput) => void | Promise<void>
  onSettled?: (data: TOutput | undefined, error: unknown, input: TInput) => void | Promise<void>
}

export interface RpcMutationResult<TInput, TOutput> {
  readonly data: Accessor<TOutput | undefined>
  readonly error: Accessor<unknown>
  readonly pending: Accessor<boolean>
  mutate(input: TInput, callOptions?: CallOptions): Promise<TOutput | undefined>
  mutateAsync(input: TInput, callOptions?: CallOptions): Promise<TOutput>
  abort(): void
  reset(): void
}

/** 声明式 RPC 变更 Hook：支持幂等键、并发受控、426/401 统一拦截与清理中止。 */
export function createRpcMutation<TInput = void, TOutput = unknown>(
  options: RpcMutationOptions<TInput, TOutput>,
): RpcMutationResult<TInput, TOutput> {
  const rpcCtx = useRpc()
  const [data, setData] = createSignal<TOutput | undefined>(undefined)
  const [error, setError] = createSignal<unknown>(undefined)
  const [pending, setPending] = createSignal(false)

  let activeAbort: AbortController | null = null
  let latestSeq = 0

  const abort = () => {
    activeAbort?.abort()
    activeAbort = null
  }

  if (options.abortOnCleanup !== false) {
    onCleanup(abort)
  }

  const mutateAsync = async (input: TInput, callOptions: CallOptions = {}): Promise<TOutput> => {
    const seq = ++latestSeq
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null
    activeAbort = controller

    if (callOptions.signal && controller) {
      if (callOptions.signal.aborted) controller.abort(callOptions.signal.reason)
      else callOptions.signal.addEventListener('abort', () => controller.abort(callOptions.signal?.reason), { once: true })
    }

    const headers: Record<string, string> = {
      ...options.headers,
      ...callOptions.headers,
    }
    if (options.idempotencyKey && !Object.keys(headers).some((k) => k.toLowerCase() === 'idempotency-key')) {
      headers['idempotency-key'] =
        typeof options.idempotencyKey === 'function' ? options.idempotencyKey() : options.idempotencyKey
    }

    flushWrite(() => {
      setPending(true)
      setError(undefined)
    })
    const mergedCall: CallOptions = {
      signal: controller?.signal ?? callOptions.signal,
      headers,
    }

    try {
      let result: TOutput
      if (options.call) {
        result = await options.call(input, mergedCall)
      } else {
        const transport = options.transport ?? rpcCtx?.transport
        if (!transport) {
          throw new Error(`createRpcMutation("${options.name}") requires transport or call`)
        }
        result = (await transport.call(options.name, input, mergedCall)) as TOutput
      }
      if (seq === latestSeq) {
        flushWrite(() => setData(() => result))
      }
      await options.onSuccess?.(result, input)
      await options.onSettled?.(result, undefined, input)
      return result
    } catch (err) {
      handleCommonRpcError(err, rpcCtx)
      if (seq === latestSeq) {
        flushWrite(() => setError(err))
      }
      await options.onError?.(err, input)
      await options.onSettled?.(undefined, err, input)
      throw err
    } finally {
      if (seq === latestSeq) {
        flushWrite(() => setPending(false))
      }
      if (activeAbort === controller) {
        activeAbort = null
      }
    }
  }

  const mutate = async (input: TInput, callOptions?: CallOptions): Promise<TOutput | undefined> => {
    try {
      return await mutateAsync(input, callOptions)
    } catch {
      return undefined
    }
  }

  const reset = () => {
    abort()
    latestSeq += 1
    flushWrite(() => {
      setData(undefined)
      setError(undefined)
      setPending(false)
    })
  }

  return { data, error, pending, mutate, mutateAsync, abort, reset }
}
