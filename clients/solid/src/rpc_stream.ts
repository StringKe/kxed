import { createEffect, createSignal, type Accessor } from 'solid-js'
import { isServer } from '@solidjs/web'
import { flushWrite } from './reactivity.js'
import { handleCommonRpcError, resolveMaybeAccessor, useRpc } from './rpc_context.js'
import type { CallOptions, Transport } from './types.js'

export type RpcStreamStatus = 'idle' | 'connecting' | 'streaming' | 'closed' | 'error'

export interface RpcStreamOptions<TInput, TItem> {
  name: string
  input?: TInput | Accessor<TInput>
  transport?: Transport
  stream?: (input: TInput, options: CallOptions) => AsyncIterable<TItem>
  enabled?: boolean | Accessor<boolean>
  maxItems?: number
  headers?: Record<string, string>
  onItem?: (item: TItem) => void
  onError?: (error: unknown) => void
  onDone?: () => void
}

export interface RpcStreamResult<TItem> {
  readonly items: Accessor<readonly TItem[]>
  readonly latest: Accessor<TItem | undefined>
  readonly status: Accessor<RpcStreamStatus>
  readonly error: Accessor<unknown>
  restart(): void
  stop(): void
}

/** 声明式 RPC 流式订阅 Hook：effect 清理时自动取消底层传输与 AbortController。 */
export function createRpcStream<TInput = void, TItem = unknown>(
  options: RpcStreamOptions<TInput, TItem>,
): RpcStreamResult<TItem> {
  const rpcCtx = useRpc()
  const [items, setItems] = createSignal<readonly TItem[]>([])
  const [latest, setLatest] = createSignal<TItem | undefined>(undefined)
  const [status, setStatus] = createSignal<RpcStreamStatus>('idle')
  const [error, setError] = createSignal<unknown>(undefined)
  const [runToken, setRunToken] = createSignal(0)

  const maxItems = options.maxItems && options.maxItems > 0 ? options.maxItems : 0
  let activeController: AbortController | null = null
  let activeFrames: AsyncIterator<unknown> | null = null

  const stop = () => {
    activeController?.abort()
    activeController = null
    const frames = activeFrames
    activeFrames = null
    void frames?.return?.()
    flushWrite(() => setStatus('closed'))
  }

  const restart = () => {
    flushWrite(() => {
      setItems([])
      setLatest(undefined)
      setError(undefined)
      setRunToken((n) => n + 1)
    })
  }

  createEffect(
    () => ({
      token: runToken(),
      isEnabled: options.enabled !== undefined ? resolveMaybeAccessor(options.enabled) : true,
      input: options.input !== undefined ? resolveMaybeAccessor(options.input) : (undefined as TInput),
    }),
    ({ isEnabled, input }) => {
      if (!isEnabled || isServer) {
        setStatus('idle')
        return
      }

      const controller = new AbortController()
      activeController = controller
      let cancelled = false

      // 输入变化会重跑本 effect，旧输入的条目不能混进新订阅的列表。
      flushWrite(() => {
        setItems([])
        setLatest(undefined)
        setStatus('connecting')
        setError(undefined)
      })

      void (async () => {
        try {
          const callOptions: CallOptions = { signal: controller.signal, headers: options.headers }
          if (options.stream) {
            const iterable = options.stream(input, callOptions)
            flushWrite(() => setStatus('streaming'))
            for await (const item of iterable) {
              if (cancelled || controller.signal.aborted) break
              flushWrite(() => {
                setLatest(() => item)
                setItems((prev) => {
                  const next = [...prev, item]
                  return maxItems > 0 && next.length > maxItems ? next.slice(next.length - maxItems) : next
                })
              })
              options.onItem?.(item)
            }
          } else {
            const transport = options.transport ?? rpcCtx?.transport
            if (!transport) {
              throw new Error(`createRpcStream("${options.name}") requires transport or stream`)
            }
            const frameStream = await transport.stream(options.name, input, callOptions)
            if (cancelled || controller.signal.aborted) {
              await frameStream.frames.return?.()
              return
            }
            activeFrames = frameStream.frames
            flushWrite(() => setStatus('streaming'))
            try {
              for (;;) {
                if (cancelled || controller.signal.aborted) break
                const next = await frameStream.frames.next()
                if (cancelled || controller.signal.aborted) break
                if (next.done || next.value.kind === 'done') break
                if (next.value.kind === 'error') {
                  throw next.value.payload
                }
                const item = next.value.payload as TItem
                flushWrite(() => {
                  setLatest(() => item)
                  setItems((prev) => {
                    const nextList = [...prev, item]
                    return maxItems > 0 && nextList.length > maxItems
                      ? nextList.slice(nextList.length - maxItems)
                      : nextList
                  })
                })
                options.onItem?.(item)
              }
            } finally {
              if (activeFrames === frameStream.frames) {
                activeFrames = null
                await frameStream.frames.return?.()
              }
            }
          }
          if (!cancelled && !controller.signal.aborted) {
            flushWrite(() => setStatus('closed'))
            options.onDone?.()
          }
        } catch (err) {
          if (cancelled || controller.signal.aborted) return
          handleCommonRpcError(err, rpcCtx)
          flushWrite(() => {
            setError(err)
            setStatus('error')
          })
          options.onError?.(err)
        }
      })()

      return () => {
        cancelled = true
        controller.abort()
        const frames = activeFrames
        activeFrames = null
        void frames?.return?.()
        if (activeController === controller) {
          activeController = null
        }
      }
    },
  )

  return { items, latest, status, error, restart, stop }
}
