// kxed procedure 客户端运行时核心：`createRpcClient`、重连迭代与全端传输再导出。
import { isRpcError, RpcError } from './errors'
import { disconnected, isReconnectable, RECONNECT, reconnectDelay, sleep } from './shared'
import type { CallOptions, Frame, FrameStream, ProcedureInfo, ProcedureKind, Reconnect, Transport } from './shared'

// kxed:reexports-begin
export { RpcError, isRpcError } from './errors'
export type { ErrorBody, FailureClass, Violation } from './errors'
export { DISCONNECTED, canonicalJson, cancelledError, disconnected, isUpgradeRequired, offlineError } from './shared'
export type { CallOptions, Frame, FrameStream, ProcedureInfo, ProcedureKind, Reconnect, Transport, WsUnsequencedDoneMode, WsUnsequencedErrorMode, WsUnsequencedStreamPolicy, WsUnsequencedTimeoutMode } from './shared'
export { fetchTransport } from './fetch'
export type { FetchOptions } from './fetch'
export { tauriTransport } from './tauri'
export type { TauriCore } from './tauri'
export { ssrCacheKey, ssrTransport } from './ssr'
export type { SsrCallFn, SsrTransportOptions } from './ssr'
export { capacitorTransport } from './capacitor'
export type { CapacitorRpcPlugin, CapacitorTransportOptions } from './capacitor'
export { webviewTransport } from './webview'
export type { WebviewIpcBridge, WebviewIpcMessage, WebviewTransportOptions } from './webview'
export { nshTransport } from './nsh'
export type { NshTransportOptions } from './nsh'
export { subAppTransport } from './subapp'
export type { SubAppBridge, SubAppMessagePort, SubAppTransportOptions } from './subapp'
export { hybridTransport } from './hybrid'
export type { DescribeDocumentLike, HybridTransport, HybridTransportOptions, Placement, VerifyPlacementOptions } from './hybrid'
// kxed:reexports-end

const LAGGED = 'topic_lagged'

export interface RpcOptions {
  transport: Transport
  reconnect?: Reconnect
  /** 客户端生成时的服务端世代，作为 `X-Kxed-Api` 发出；生成的 `createRpc` 自动填写。 */
  apiVersion?: number
}

const dropLastEventId = (call: CallOptions): CallOptions => (call.headers ? { ...call, headers: Object.fromEntries(Object.entries(call.headers).filter(([k]) => k.toLowerCase() !== 'last-event-id')) } : call)

const resumable = (kind: ProcedureKind | undefined) => kind === 'query' || kind === 'subscription'

/** mutation 与不知道 kind 的调用（可能是 mutation）不许传输层按无 seq 策略重订、把超时当正常结束：重调会重复副作用，提前结束会掩盖执行了一半。 */
const guardedCall = (call: CallOptions, kind: ProcedureKind | undefined): CallOptions => (resumable(kind) ? call : { ...call, unsequenced: { ...call.unsequenced, onDone: 'complete', onRecoverableError: 'error', onTimeout: 'error' } })

/** query 流与 subscription 断线、超时或服务端 503 排空后按退避重新调用并继续产出；mutation 流报错，重调会重复副作用。 */
async function* iterate(options: RpcOptions, name: string, input: unknown, call: CallOptions, known?: ProcedureKind, first?: Promise<FrameStream>): AsyncGenerator<unknown> {
  const policy = options.reconnect ?? RECONNECT
  let attempt = 0
  let pending = first
  let kind = known
  let cursor: string | undefined
  const resetCursor = () => ((kind = 'subscription'), (cursor = ''))
  for (;;) {
    let opened: FrameStream | undefined
    // 类型未知时这次打开带着 guardedCall 加的策略，传输因此报告的 noAutoReconnect 不是调用方的选择；能否重连按服务端随后告知的类型决定。
    const guarded = !resumable(kind)
    try {
      const nextCall = cursor === undefined ? call : { ...call, headers: { ...dropLastEventId(call).headers, 'last-event-id': cursor } }
      const source = pending ?? options.transport.stream(name, input, guardedCall(nextCall, kind))
      pending = undefined
      opened = await source
      kind ??= opened.kind
      for (;;) {
        const next = await opened.frames.next()
        if (call.signal?.aborted) return
        if (next.done) throw disconnected(`${name}: the stream ended before done`)
        const frame = next.value
        if (frame.kind === 'done') return
        if (frame.kind === 'item') {
          attempt = 0
          kind ??= opened.kind
          if (kind === 'mutation' && frame.seq !== undefined) throw new RpcError(400, { error: 'rpc_invalid_frame', message: 'a mutation stream cannot carry a resume cursor' })
          if (typeof frame.seq === 'number') cursor = frame.epoch ? `${frame.epoch}:${frame.seq}` : String(frame.seq)
          yield frame.payload
          continue
        }
        if ((frame.payload.error === LAGGED || frame.payload.code === LAGGED) && (kind === 'subscription' || kind === undefined)) {
          resetCursor()
          break
        }
        throw frame.payload instanceof RpcError ? frame.payload : new RpcError(frame.payload.status ?? 0, frame.payload)
      }
    } catch (error) {
      if (call.signal?.aborted) return
      // WebSocket 在流打开之后才由服务端告知类型，断线时再取一次。
      kind ??= opened?.kind
      if (opened?.noAutoReconnect && !guarded) throw error
      if (isRpcError(error, LAGGED) && (kind === 'subscription' || kind === undefined)) resetCursor()
      else if (!isReconnectable(error) || kind === 'mutation' || kind === undefined) throw error
    } finally {
      await opened?.frames.return?.()
    }
    await sleep(reconnectDelay(policy, attempt++), call.signal)
    if (call.signal?.aborted) return
  }
}

const streamExpected = (name: string) => new RpcError(0, { error: 'rpc_stream_expected', message: `${name} returns a stream; iterate it with for await` })

/** 响应形状未知时按帧取值：一条 `item` 后接 `done` 是值，`done` 前出现第二条 `item` 是流。 */
async function unaryValue(name: string, frames: AsyncIterator<Frame>): Promise<unknown> {
  let value: unknown = undefined
  let items = 0
  try {
    for (;;) {
      const next = await frames.next()
      if (next.done) throw disconnected(`${name}: the stream ended before done`)
      const frame = next.value
      if (frame.kind === 'done') return value
      if (frame.kind === 'error') throw new RpcError(frame.payload.status ?? 0, frame.payload)
      if (++items > 1) throw streamExpected(name)
      value = frame.payload
    }
  } finally {
    await frames.return?.()
  }
}

/** 没有描述的一次调用立即发出：值的响应用 `await` 取，流的响应用 `for await` 读，两者共用这一次请求。 */
export type RpcCall<T = unknown> = Promise<T> & AsyncIterable<T>

function undescribed(options: RpcOptions, name: string, input: unknown, call: CallOptions): RpcCall {
  const opened = options.transport.stream(name, input, guardedCall(call, undefined))
  let started = false
  const value = opened.then(async (reply) => {
    if (reply.single) return reply.single.value
    if (reply.unshaped && !started) return unaryValue(name, reply.frames)
    if (!started) await reply.frames.return?.()
    throw streamExpected(name)
  })
  // 只被 for await 读的流不会有人 await 这个值，它的拒绝不能变成未处理的 rejection。
  value.catch(() => undefined)
  return Object.assign(value, {
    [Symbol.asyncIterator]: () => {
      const reuse = started ? undefined : opened
      started = true
      return iterate(options, name, input, call, undefined, reuse)
    },
  })
}

/** `rpc.orders.create(input)` 发出 `orders.create`，`rpc.createOrder(input)` 发出 `create_order`。 */
export function procedureName(path: readonly string[]): string {
  return path.map((segment) => segment.replace(/[A-Z]/g, (letter) => `_${letter.toLowerCase()}`)).join('.')
}

/** 按属性路径拼出 procedure 名的客户端；`procedures` 是生成代码给出的 kind 与 stream，页面脚本里为空。生成的 kxed-rpc.ts 用带类型的 `createRpc` 包住它。 */
export function createRpcClient<T = Record<string, unknown>>(options: RpcOptions, procedures: Readonly<Record<string, ProcedureInfo>> = {}): T {
  const invoke = (path: string[], input: unknown, given: CallOptions = {}): unknown => {
    const call = options.apiVersion === undefined ? given : { ...given, headers: { 'x-kxed-api': String(options.apiVersion), ...given.headers } }
    const name = procedureName(path)
    const info = procedures[name]
    const stream = () => iterate(options, name, input, call, info?.kind)
    if (info?.stream) return { [Symbol.asyncIterator]: stream }
    if (info) return options.transport.call(name, input, call)
    return undescribed(options, name, input, call)
  }
  const node = (path: string[]): unknown =>
    new Proxy(() => undefined, {
      get: (_, property) => (typeof property === 'string' && property !== 'then' ? node([...path, property]) : undefined),
      apply: (_, __, args: unknown[]) => invoke(path, args[0], args[1] as CallOptions | undefined),
    })
  return node([]) as T
}
