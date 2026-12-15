import { Show, createEffect, createMemo, createSignal, flush, untrack } from 'solid-js'
import type { JSX } from '@solidjs/web'
import type { Connection } from '@kxed/solid'

export type CountdownFormat = 'seconds' | 'mm:ss' | 'ss.d'
export type CountdownState = 'running' | 'warning' | 'expired'

export interface CountdownBarProps {
  targetTimeMs: number
  durationMs?: number
  connection?: Pick<Connection, 'serverNow'>
  now?: () => number
  intervalMs?: number
  warningThresholdMs?: number
  label?: string
  format?: CountdownFormat
  formatter?: (remainingMs: number) => string
  onExpire?: () => void
  class?: string
}

/** 计算距离目标截止时间戳的剩余毫秒数，结果下界钳位为 0。 */
export function computeRemainingMs(targetTimeMs: number, nowMs: number): number {
  if (!Number.isFinite(targetTimeMs) || !Number.isFinite(nowMs)) return 0
  return Math.max(0, Math.round(targetTimeMs - nowMs))
}

/** 按指定格式将剩余毫秒数转换为可读倒计时文本。 */
export function formatCountdown(remainingMs: number, format: CountdownFormat = 'seconds'): string {
  const safeMs = Math.max(0, Number.isFinite(remainingMs) ? remainingMs : 0)
  if (format === 'ss.d') {
    const tenths = Math.ceil(safeMs / 100) / 10
    return `${tenths.toFixed(1)}s`
  }
  const totalSeconds = Math.ceil(safeMs / 1000)
  if (format === 'mm:ss') {
    const minutes = Math.floor(totalSeconds / 60)
    const seconds = totalSeconds % 60
    return `${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`
  }
  return `${totalSeconds}s`
}

/** 基于 @kxed/solid Connection.serverNow() 校准的高频倒计时组件，采用纯 Solid 细粒度更新。 */
export function CountdownBar(props: CountdownBarProps): JSX.Element {
  const readNow = (): number => {
    if (props.now) return props.now()
    if (props.connection) return untrack(() => props.connection!.serverNow())
    return Date.now()
  }

  const initialRemaining = untrack(() => computeRemainingMs(props.targetTimeMs, readNow()))
  const [remainingMs, setRemainingMs] = createSignal(initialRemaining)
  const [baselineDurationMs, setBaselineDurationMs] = createSignal(
    untrack(() => Math.max(1, props.durationMs ?? initialRemaining)),
  )

  createEffect(
    () => ({
      target: props.targetTimeMs,
      interval: Math.max(16, props.intervalMs ?? 100),
      duration: props.durationMs,
    }),
    ({ target, interval, duration }) => {
      const initial = computeRemainingMs(target, readNow())
      setRemainingMs(initial)
      setBaselineDurationMs(Math.max(1, duration ?? initial))

      let expiredNotified = initial === 0
      if (expiredNotified) {
        props.onExpire?.()
        return
      }

      const timer = setInterval(() => {
        const next = computeRemainingMs(target, readNow())
        flush(() => {
          setRemainingMs(next)
        })
        if (next === 0 && !expiredNotified) {
          expiredNotified = true
          clearInterval(timer)
          props.onExpire?.()
        }
      }, interval)

      return () => {
        clearInterval(timer)
      }
    },
  )

  const state = createMemo<CountdownState>(() => {
    const rem = remainingMs()
    if (rem <= 0) return 'expired'
    const warningThreshold = props.warningThresholdMs ?? 5000
    if (rem <= warningThreshold) return 'warning'
    return 'running'
  })

  const progressValue = createMemo(() => {
    const total = Math.max(1, props.durationMs ?? baselineDurationMs())
    const ratio = Math.max(0, Math.min(1, remainingMs() / total))
    return Math.round(ratio * 1000)
  })

  const displayText = createMemo(() => {
    const rem = remainingMs()
    if (props.formatter) return props.formatter(rem)
    return formatCountdown(rem, props.format ?? 'seconds')
  })

  return (
    <div
      class={props.class ? `gfw-countdown ${props.class}` : 'gfw-countdown'}
      data-state={state()}
      role="timer"
      aria-live="off"
    >
      <div class="gfw-countdown-header">
        <Show when={props.label}>
          <span class="gfw-countdown-label">{props.label}</span>
        </Show>
        <span class="gfw-countdown-value">{displayText()}</span>
      </div>
      <progress class="gfw-countdown-progress" max={1000} value={progressValue()} />
    </div>
  )
}
