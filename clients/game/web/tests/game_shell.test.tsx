import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { createSignal, flush } from 'solid-js'
import { render } from '@solidjs/web'
import { createConnection, createPlatformAdapter } from '@kxed/solid'
import { createGameI18n } from '@kxed/game-core'
import {
  DEFAULT_GAME_SHELL_MESSAGES,
  GameShell,
  detectViewportOrientation,
  normalizeProgress,
} from '../src/game_shell'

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
    expect(host.textContent).toContain(DEFAULT_GAME_SHELL_MESSAGES.loading)
    expect(host.textContent).toContain(DEFAULT_GAME_SHELL_MESSAGES.rotateToLandscape)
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
    expect(host.textContent).toContain(DEFAULT_GAME_SHELL_MESSAGES.disconnected)
    const retryBtn = host.querySelector('.kxed-button--primary') as HTMLButtonElement
    expect(retryBtn.textContent).toBe(DEFAULT_GAME_SHELL_MESSAGES.retry)
    retryBtn.click()
    expect(onRetry).toHaveBeenCalledTimes(1)

    connection.markConnected()
    expect(host.querySelector('.gfw-shell-mask--reconnect')).toBeNull()

    dispose()
    connection.dispose()
    platform.dispose()
    host.remove()
  })

  it('支持通过 createGameI18n 与 messages 注入多语言文案并同步 lang/dir，样式消费 --kxed-safe-area-*', async () => {
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      messages: {
        en: { 'kxed.shell.loading': 'Preparing assets...' },
        'hi-IN': {
          'kxed.shell.loading': 'लोड हो रहा है...',
          'kxed.shell.rotateToPortrait': 'कृपया फ़ोन को सीधा करें',
        },
        'ur-IN': {
          'kxed.shell.loading': 'لوڈ ہو رہا ہے...',
        },
      },
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const dispose = render(
      () => (
        <GameShell
          i18n={i18n}
          loading={true}
          loadingProgress={50}
          requiredOrientation="portrait"
          orientationOverride="landscape"
        >
          <main>Stage</main>
        </GameShell>
      ),
      host,
    )

    const shell = host.querySelector('.gfw-shell') as HTMLElement
    expect(shell.getAttribute('lang')).toBe('en')
    expect(shell.getAttribute('dir')).toBe('ltr')
    expect(host.textContent).toContain('Preparing assets...')
    expect(host.textContent).toContain(DEFAULT_GAME_SHELL_MESSAGES.rotateToPortrait)

    await i18n.setLocale('hi-IN')
    expect(shell.getAttribute('lang')).toBe('hi-IN')
    expect(host.textContent).toContain('लोड हो रहा है...')
    expect(host.textContent).toContain('कृपया फ़ोन को सीधा करें')

    await i18n.setLocale('ur-IN')
    expect(shell.getAttribute('lang')).toBe('ur-IN')
    expect(shell.getAttribute('dir')).toBe('rtl')
    expect(host.textContent).toContain('لوڈ ہو رہا ہے...')

    const cssPath = resolve(process.cwd(), 'src/styles.css')
    const css = readFileSync(cssPath, 'utf8')
    expect(css).toContain('var(--kxed-safe-area-top, env(safe-area-inset-top, 0px))')
    expect(css).toContain('var(--kxed-safe-area-bottom, env(safe-area-inset-bottom, 0px))')
    expect(css).toContain(':root:lang(ur)')
    expect(css).toContain('Noto Naskh Arabic')

    dispose()
    i18n.dispose()
    host.remove()
  })
})
