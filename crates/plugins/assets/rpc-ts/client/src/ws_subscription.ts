// WebSocket 订阅状态机：有 seq 可靠流带 resume_from/resume_epoch 续传，无 seq 流按显式策略处理超时、done 与可恢复错误重订；所有重订共用一套指数退避。
import { isRpcError, RpcError } from './errors'
import { isReconnectable, reconnectDelay, sleep } from './shared'
import type { Frame, Reconnect } from './shared'
import { DISPOSED, isDefaultRecoverableWsError, isWsStreamTimeoutError, streamClosedError } from './ws_support'
import type { Inbox, resolveUnsequencedPolicy, WsSubscriptionStateEvent } from './ws_support'

/** 驱动单条 WebSocket 订阅：可靠订阅带 `lastSeq` 与 `epoch` 续传，无 `seq` 流严格遵循 `policy` 且不关闭共享连接。 */
export async function* runWsSubscription(runner: {
  id: number
  name: string
  initial: { ok: true; inbox: InstanceType<typeof Inbox> } | { ok: false; error: unknown }
  /** `delivered` 为真时订阅已交付过数据，续传不再挂首帧超时与首条数据预算。 */
  openAttempt: (resumeFrom: number | undefined, resumeEpoch: string | undefined, delivered: boolean) => Promise<InstanceType<typeof Inbox>>
  signal: AbortSignal | undefined
  /** 传输已 `dispose()` 或收到终局关闭码时的错误。 */
  terminalError: () => RpcError | undefined
  policy: ReturnType<typeof resolveUnsequencedPolicy>
  reconnect: Reconnect
  onState: (event: WsSubscriptionStateEvent) => void
}): AsyncGenerator<Frame> {
  const { id, name, openAttempt, signal, terminalError, policy, onState } = runner
  let inbox: InstanceType<typeof Inbox> | undefined = runner.initial.ok ? runner.initial.inbox : undefined
  let initialError: unknown = runner.initial.ok ? undefined : runner.initial.error
  let pendingResubscribe: { reason?: RpcError } | undefined
  let lastSeq: number | undefined
  let lastEpoch: string | undefined
  let delivered = false
  let attempt = 0
  let failures = 0
  let active = false
  let closedError: RpcError | undefined

  const stopped = () => signal?.aborted || terminalError() !== undefined
  const underCap = () => !(typeof policy.maxResubscribeAttempts === 'number' && policy.maxResubscribeAttempts > 0 && attempt >= policy.maxResubscribeAttempts)
  const canResubscribeUnsequenced = (error: unknown): error is RpcError => {
    if (policy.onRecoverableError !== 'resubscribe' || !(error instanceof RpcError) || stopped()) return false
    if (isRpcError(error, DISPOSED) || isWsStreamTimeoutError(error) || !underCap()) return false
    return policy.isRecoverableError ? policy.isRecoverableError(error) : isDefaultRecoverableWsError(error)
  }
  const canResume = (error: unknown): error is RpcError => lastSeq !== undefined && error instanceof RpcError && isReconnectable(error) && !stopped()

  try {
    for (;;) {
      try {
        if (pendingResubscribe) {
          const reason = pendingResubscribe.reason
          pendingResubscribe = undefined
          active = false
          attempt += 1
          onState({ id, name, state: 'reconnecting', attempt, lastSeq, error: reason })
          await sleep(reconnectDelay(runner.reconnect, failures++), signal)
          if (signal?.aborted) return
          const fatal = terminalError()
          if (fatal) throw fatal
          inbox = await openAttempt(lastSeq, lastEpoch, delivered)
        }
        if (initialError !== undefined) {
          const pendingError = initialError
          initialError = undefined
          throw pendingError
        }
        if (!inbox) return
        for (;;) {
          const next = await inbox.next()
          if (next.done) return
          const frame = next.value
          if (frame.kind === 'item') {
            if (typeof frame.seq === 'number') {
              lastSeq = frame.seq
              lastEpoch = frame.epoch
            }
            delivered = true
            failures = 0
            if (!active) {
              active = true
              onState({ id, name, state: 'active', attempt, lastSeq })
            }
            yield frame
            continue
          }
          if (frame.kind === 'done') {
            if (lastSeq === undefined) {
              if (policy.onDone === 'error') {
                const err = streamClosedError(name)
                closedError = err
                throw err
              }
              if (policy.onDone === 'resubscribe') {
                await inbox.return()
                inbox = undefined
                if (signal?.aborted) return
                const fatal = terminalError()
                if (fatal) throw fatal
                if (!underCap()) {
                  const err = streamClosedError(name)
                  closedError = err
                  throw err
                }
                pendingResubscribe = {}
                break
              }
            }
            yield frame
            continue
          }
          const rpcError = new RpcError(frame.payload.status ?? 0, frame.payload)
          // 服务端排空时发 503 错误帧：可靠流在这里带游标续传，交给外层会丢掉游标。
          if (canResume(rpcError) || (lastSeq === undefined && canResubscribeUnsequenced(rpcError))) {
            await inbox.return()
            inbox = undefined
            pendingResubscribe = { reason: rpcError }
            break
          }
          closedError = rpcError
          yield frame
        }
      } catch (error) {
        if (lastSeq === undefined && isWsStreamTimeoutError(error) && policy.onTimeout === 'complete') {
          yield { kind: 'done' }
          return
        }
        if (canResume(error) || (lastSeq === undefined && canResubscribeUnsequenced(error))) {
          await inbox?.return()
          inbox = undefined
          pendingResubscribe = { reason: error }
          continue
        }
        if (error instanceof RpcError) closedError = error
        throw error
      }
    }
  } finally {
    await inbox?.return()
    onState({ id, name, state: 'closed', attempt, lastSeq, error: closedError })
  }
}
