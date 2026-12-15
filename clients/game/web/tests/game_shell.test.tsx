import { describe, expect, it, vi } from 'vitest'
import { createSignal, flush } from 'solid-js'
import { render } from '@solidjs/web'
import { createConnection, createPlatformAdapter } from '@kxed/solid'
import { GameShell, detectViewportOrientation, normalizeProgress } from '../src/game_shell'

describe('GameShell helpers', () => {
  it('正确判定横竖屏与归一化进度百分比', () => {
    expect(detectViewportOrientation(1280, 720)).toBe('landscape')
    expect(detectViewportOrientation(390, 844)).toBe('portrait')
    expect(normalizeProgress(0.42)).toBe(42)
    expect(normalizeProgress(78)).toBe(78)
    expect(normalizeProgress(150)).toBe(100)
    expect(normalizeProgress(-5)).toBe(0)
  })
})

describe('GameShell', () => {
  it('基于 @kxed/solid Connection 与 PlatformAdapter 响应式展示 Loading 进度罩、重连遮罩与方向提示', () => {
    const host = document.createElement('div')
    document.body.appendChild(host)

    const connection = createConnection({
      transport: {
        call: async () => undefined,
        stream: async () => ({ frames: (async function* () {})() }),
      },
    })
    connection.markConnected()

    const platform = createPlatformAdapter({
      globals: {
        window: { navigator: { userAgent: 'iPhone', maxTouchPoints: 5 } },
      },
    })

    const [loading, setLoading] = createSignal(true)
    const [progress, setProgress] = createSignal(0.35)
    const [orientation, setOrientation] = createSignal<'landscape' | 'portrait'>('portrait')
    const onRetry = vi.fn()

    const dispose = render(
      () => (
        <GameShell
          connection={connection}
          platform={platform}
          loading={loading()}
          loadingProgress={progress()}
          requiredOrientation="landscape"
          orientationOverride={orientation()}
          onRetry={onRetry}
        >
          <main>主场景</main>
        </GameShell>
      ),
      host,
    )

    const shell = host.querySelector('.gfw-shell') as HTMLElement
    expect(shell.classList.contains('gfw-shell--safe-area')).toBe(true)
    expect(shell.classList.contains('gfw-shell--mobile')).toBe(true)
    expect(host.querySelector('.gfw-shell-mask--loading')).not.toBeNull()
    expect(host.textContent).toContain('35%')
    expect(host.querySelector('.gfw-shell-mask--orientation')).not.toBeNull()

    flush(() => {
      setLoading(false)
      setOrientation('landscape')
    })
    expect(host.querySelector('.gfw-shell-mask--loading')).toBeNull()
    expect(host.querySelector('.gfw-shell-mask--orientation')).toBeNull()

    connection.markDisconnected(new Error('network lost'))
    expect(host.querySelector('.gfw-shell-mask--reconnect')).not.toBeNull()
    const retryBtn = host.querySelector('.kxed-button--primary') as HTMLButtonElement
    retryBtn.click()
    expect(onRetry).toHaveBeenCalledTimes(1)

    connection.markConnected()
    expect(host.querySelector('.gfw-shell-mask--reconnect')).toBeNull()

    dispose()
    connection.dispose()
    platform.dispose()
    host.remove()
  })
})
