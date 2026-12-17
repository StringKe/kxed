// WebSocket 订阅状态机：有 seq 可靠流带 resume_from 续传，无 seq 流按显式策略处理超时、done 与可恢复错误重订。
import { isRpcError, RpcError } from './errors'
import type { Frame } from './shared'
import { DISPOSED, isDefaultRecoverableWsError, isWsStreamTimeoutError, streamClosedError } from './ws_support'
import type { Inbox, ResolvedUnsequencedPolicy, WsSubscriptionStateEvent } from './ws_support'

export interface SubscriptionRunner {
  name: string
  initial: { ok: true; inbox: Inbox } | { ok: false; error: unknown }
  openAttempt: (resumeFrom?: number) => Promise<Inbox>
  signal: AbortSignal | undefined
  isDisposed: () => boolean
  isTerminal: () => boolean
  policy: ResolvedUnsequencedPolicy
  onState: (event: WsSubscriptionStateEvent) => void
}

function canResubscribeUnsequencedError(error: unknown, policy: ResolvedUnsequencedPolicy, attempt: number, signal: AbortSignal | undefined, isDisposed: () => boolean, isTerminal: () => boolean): error is RpcError {
  if (policy.onRecoverableError !== 'resubscribe') return false
  if (!(error instanceof RpcError)) return false
  if (signal?.aborted || isDisposed() || isTerminal()) return false
  if (isRpcError(error, DISPOSED) || isWsStreamTimeoutError(error)) return false
  if (typeof policy.maxResubscribeAttempts === 'number' && policy.maxResubscribeAttempts > 0 && attempt >= policy.maxResubscribeAttempts) {
    return false
  }
  return policy.isRecoverableError ? policy.isRecoverableError(error) : isDefaultRecoverableWsError(error)
}

function canResubscribeUnsequencedDone(policy: ResolvedUnsequencedPolicy, attempt: number, signal: AbortSignal | undefined, isDisposed: () => boolean, isTerminal: () => boolean): boolean {
  if (policy.onDone !== 'resubscribe') return false
  if (signal?.aborted || isDisposed() || isTerminal()) return false
  return !(typeof policy.maxResubscribeAttempts === 'number' && policy.maxResubscribeAttempts > 0 && attempt >= policy.maxResubscribeAttempts)
}

async function waitResubscribeDelay(policy: ResolvedUnsequencedPolicy, attempt: number, signal: AbortSignal | undefined, isDisposed: () => boolean, isTerminal: () => boolean): Promise<boolean> {
  if (signal?.aborted || isDisposed() || isTerminal()) return false
  const raw = typeof policy.resubscribeDelayMs === 'function' ? policy.resubscribeDelayMs(attempt) : (policy.resubscribeDelayMs ?? 0)
  if (raw <= 0) return true
  await new Promise<void>((resolve) => {
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, raw)
    const onAbort = () => {
      clearTimeout(timer)
      resolve()
    }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
  return !signal?.aborted && !isDisposed() && !isTerminal()
}

/** 驱动单条 WebSocket 订阅：可靠订阅带 `lastSeq` 续传，无 `seq` 流严格遵循 `policy` 且不关闭共享连接。 */
export async function* runWsSubscription(runner: SubscriptionRunner): AsyncGenerator<Frame> {
  const { name, openAttempt, signal, isDisposed, isTerminal, policy, onState } = runner
  let inbox: Inbox | undefined = runner.initial.ok ? runner.initial.inbox : undefined
  let initialError: unknown = runner.initial.ok ? undefined : runner.initial.error
  let pendingResubscribe: { resumeFrom?: number; reason?: RpcError } | undefined
  let lastSeq: number | undefined
  let attempt = 0
  let active = false
  let closedError: RpcError | undefined

  try {
    for (;;) {
      try {
        if (pendingResubscribe) {
          const nextReq = pendingResubscribe
          pendingResubscribe = undefined
          active = false
          attempt += 1
          onState({ name, state: 'reconnecting', attempt, lastSeq, error: nextReq.reason })
          if (nextReq.resumeFrom === undefined) {
            const proceed = await waitResubscribeDelay(policy, attempt, signal, isDisposed, isTerminal)
            if (!proceed) return
          }
          inbox = await openAttempt(nextReq.resumeFrom)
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
            if (typeof frame.seq === 'number') lastSeq = frame.seq
            if (!active) {
              active = true
              onState({ name, state: 'active', attempt, lastSeq })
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
                if (!canResubscribeUnsequencedDone(policy, attempt, signal, isDisposed, isTerminal)) {
                  if (signal?.aborted || isDisposed() || isTerminal()) return
                  const err = streamClosedError(name)
                  closedError = err
                  throw err
                }
                pendingResubscribe = { resumeFrom: undefined }
                break
              }
            }
            yield frame
            continue
          }
          const rpcError = new RpcError(frame.payload.status ?? 0, frame.payload)
          if (lastSeq === undefined && canResubscribeUnsequencedError(rpcError, policy, attempt, signal, isDisposed, isTerminal)) {
            await inbox.return()
            inbox = undefined
            pendingResubscribe = { resumeFrom: undefined, reason: rpcError }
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
        if (lastSeq !== undefined && isRpcError(error, 'rpc_disconnected') && !signal?.aborted && !isDisposed() && !isTerminal()) {
          await inbox?.return()
          inbox = undefined
          pendingResubscribe = { resumeFrom: lastSeq, reason: error }
          continue
        }
        if (lastSeq === undefined && canResubscribeUnsequencedError(error, policy, attempt, signal, isDisposed, isTerminal)) {
          await inbox?.return()
          inbox = undefined
          pendingResubscribe = { resumeFrom: undefined, reason: error }
          continue
        }
        if (error instanceof RpcError) closedError = error
        throw error
      }
    }
  } finally {
    await inbox?.return()
    onState({ name, state: 'closed', attempt, lastSeq, error: closedError })
  }
}
