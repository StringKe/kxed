import { describe, expect, it, vi } from 'vitest'
import { render } from 'solid-js/web'
import { createGameConnection } from '@stringke/game-framework-core'
import { CountdownBar, computeRemainingMs, formatCountdown } from '../src/countdown'

describe('countdown helpers', () => {
  it('准确计算剩余毫秒并钳位下界为 0', () => {
    expect(computeRemainingMs(15000, 10000)).toBe(5000)
    expect(computeRemainingMs(9000, 10000)).toBe(0)
    expect(computeRemainingMs(Number.NaN, 10000)).toBe(0)
  })

  it('支持多种倒计时文本格式', () => {
    expect(formatCountdown(4200, 'seconds')).toBe('5s')
    expect(formatCountdown(65000, 'mm:ss')).toBe('01:05')
    expect(formatCountdown(3210, 'ss.d')).toBe('3.3s')
    expect(formatCountdown(0, 'ss.d')).toBe('0.0s')
  })
})

describe('CountdownBar', () => {
  it('基于 GameConnection.serverNow() 校准并在到期时仅回调一次', () => {
    vi.useFakeTimers()
    try {
      let localNow = 10000
      const connection = createGameConnection({
        transport: {
          call: async () => undefined,
          stream: async () => ({ frames: (async function* () {})() }),
        },
        now: () => localNow,
      })
      // 模拟服务端时钟领先本地 2000ms
      connection.applyClockSample(12000, 0)

      const host = document.createElement('div')
      document.body.appendChild(host)
      const onExpire = vi.fn()

      const dispose = render(
        () => (
          <CountdownBar
            targetTimeMs={18000}
            durationMs={10000}
            connection={connection}
            intervalMs={100}
            warningThresholdMs={3000}
            label="回合剩余"
            onExpire={onExpire}
          />
        ),
        host,
      )

      const root = host.querySelector('.gfw-countdown') as HTMLElement
      expect(root.getAttribute('data-state')).toBe('running')
      expect(host.textContent).toContain('6s')

      localNow = 14000
      vi.advanceTimersByTime(100)
      expect(root.getAttribute('data-state')).toBe('warning')
      expect(host.textContent).toContain('2s')

      localNow = 17000
      vi.advanceTimersByTime(100)
      expect(root.getAttribute('data-state')).toBe('expired')
      expect(host.textContent).toContain('0s')
      expect(onExpire).toHaveBeenCalledTimes(1)

      vi.advanceTimersByTime(500)
      expect(onExpire).toHaveBeenCalledTimes(1)

      dispose()
      connection.dispose()
      host.remove()
    } finally {
      vi.useRealTimers()
    }
  })
})
