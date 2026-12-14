// Tauri 2 IPC 传输实现。
import { RpcError } from './errors'
import type { ErrorBody } from './errors'
import { ACK_EVERY, cancelledError, frameQueue, headerOf, toRpcError } from './shared'
import type { Frame, Transport } from './shared'

/** `@tauri-apps/api/core` 里本运行时用到的两项；缺省取 `withGlobalTauri` 放出的 `window.__TAURI__.core`。 */
export interface TauriCore {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>
  Channel: new () => { onmessage: (frame: Frame) => void }
}

/** 经 `invoke("kxed_rpc")` 调用；去向、token 与身份都在 Rust 侧，取消映射到 `kxed_rpc_cancel`。 */
export function tauriTransport(core: TauriCore | undefined = (globalThis as { __TAURI__?: { core?: TauriCore } }).__TAURI__?.core): Transport {
  if (!core) throw new Error('tauriTransport needs @tauri-apps/api/core or app.withGlobalTauri')
  const tauri = core
  let next = 0
  const callId = () => `${Date.now().toString(36)}-${(next++).toString(36)}`
  const fail = (error: unknown) => (error instanceof RpcError ? error : toRpcError(error))
  return {
    async call(name, input, options) {
      const signal = options.signal
      if (signal?.aborted) throw signal.reason ?? cancelledError()
      const id = callId()
      return new Promise((resolve, reject) => {
        const onAbort = () => {
          void tauri.invoke('kxed_rpc_cancel', { callId: id })
          reject(signal?.reason ?? cancelledError())
        }
        signal?.addEventListener('abort', onAbort, { once: true })
        tauri
          .invoke('kxed_rpc', { name, input: input ?? null, callId: id, idempotencyKey: headerOf(options.headers, 'idempotency-key'), confirmation: headerOf(options.headers, 'x-password-confirmation'), onFrame: null })
          .then(resolve, (error) => reject(fail(error)))
          .finally(() => signal?.removeEventListener('abort', onAbort))
      })
    },
    async stream(name, input, options) {
      if (options.signal?.aborted) throw options.signal.reason ?? cancelledError()
      const id = callId()
      const channel = new tauri.Channel()
      const queue = frameQueue()
      channel.onmessage = queue.push
      const onAbort = () => {
        void tauri.invoke('kxed_rpc_cancel', { callId: id })
        queue.push({ kind: 'done' })
      }
      options.signal?.addEventListener('abort', onAbort, { once: true })
      // invoke 只表示 IPC 本身成没成功，流的结局全部走 Channel 帧。
      tauri.invoke('kxed_rpc', { name, input: input ?? null, callId: id, idempotencyKey: headerOf(options.headers, 'idempotency-key'), confirmation: headerOf(options.headers, 'x-password-confirmation'), onFrame: channel }).catch((error) => queue.push({ kind: 'error', payload: fail(error) as ErrorBody }))
      let consumed = 0
      let finished = false
      const frames: AsyncIterator<Frame> = {
        async next() {
          const frame = await queue.shift()
          if (frame.kind === 'item' && ++consumed % ACK_EVERY === 0) {
            void tauri.invoke('kxed_rpc_ack', { callId: id, n: ACK_EVERY })
          }
          if (frame.kind === 'done' || frame.kind === 'error') {
            finished = true
            options.signal?.removeEventListener('abort', onAbort)
          }
          return { value: frame, done: false }
        },
        async return() {
          options.signal?.removeEventListener('abort', onAbort)
          queue.close()
          if (!finished) void tauri.invoke('kxed_rpc_cancel', { callId: id })
          return { value: undefined, done: true }
        },
      }
      return { frames }
    },
  }
}
