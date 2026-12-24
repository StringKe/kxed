import { Show, createMemo, createSignal, onSettled } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { ReconnectOverlay, type Connection, type ConnectionStatus, type PlatformAdapter } from '@kxed/solid'
import type { GameI18n } from '@kxed/game-core'

export type ScreenOrientation = 'landscape' | 'portrait'
export type OrientationRequirement = ScreenOrientation | 'any'

export interface GameShellMessages {
  loading: string
  rotateToPortrait: string
  rotateToLandscape: string
  reconnecting: string
  disconnected: string
  retry: string
}

export const DEFAULT_GAME_SHELL_MESSAGES: Readonly<GameShellMessages> = Object.freeze({
  loading: 'Loading...',
  rotateToPortrait: 'Please rotate your device to portrait mode',
  rotateToLandscape: 'Please rotate your device to landscape mode',
  reconnecting: 'Connection unstable, reconnecting...',
  disconnected: 'Connection lost. Please try again.',
  retry: 'Reconnect',
})

const SHELL_MESSAGE_KEYS: Readonly<Record<keyof GameShellMessages, string>> = {
  loading: 'kxed-shell-loading',
  rotateToPortrait: 'kxed-shell-rotate-to-portrait',
  rotateToLandscape: 'kxed-shell-rotate-to-landscape',
  reconnecting: 'kxed-shell-reconnecting',
  disconnected: 'kxed-shell-disconnected',
  retry: 'kxed-shell-retry',
}

export interface GameShellProps {
  connection?: Pick<Connection, 'status' | 'reconnectAttempt' | 'rttMs'>
  platform?: Pick<PlatformAdapter, 'info' | 'hidden' | 'safeArea'>
  i18n?: Pick<GameI18n, 't' | 'hasKey' | 'locale' | 'dir'>
  messages?: Partial<GameShellMessages>
  loading?: boolean
  loadingProgress?: number
  loadingLabel?: string
  requiredOrientation?: OrientationRequirement
  orientationOverride?: ScreenOrientation
  orientationLabel?: string
  showReconnectOverlay?: boolean
  reconnectLabel?: string
  disconnectedLabel?: string
  retryLabel?: string
  onRetry?: () => void
  safeArea?: boolean
  class?: string
  loadingSlot?: JSX.Element
  reconnectSlot?: JSX.Element
  orientationSlot?: JSX.Element
  hud?: JSX.Element
  children?: JSX.Element
}

export function detectViewportOrientation(width: number, height: number): ScreenOrientation {
  return width >= height ? 'landscape' : 'portrait'
}

/** 将 0..1 或 0..100 的进度值统一归一化到 0..100 的整数百分比。 */
export function normalizeProgress(value: number | undefined): number {
  if (value === undefined || !Number.isFinite(value)) return 0
  const scaled = value > 0 && value <= 1 ? value * 100 : value
  return Math.max(0, Math.min(100, Math.round(scaled)))
}

function readWindowOrientation(): ScreenOrientation {
  if (typeof window === 'undefined') return 'landscape'
  return detectViewportOrientation(window.innerWidth || 1, window.innerHeight || 1)
}

/** 统一游戏外壳：消费 `--kxed-safe-area-*` 变量与可注入多语言文案，提供加载、重连与横竖屏提示。 */
export function GameShell(props: GameShellProps): JSX.Element {
  const [detectedOrientation, setDetectedOrientation] = createSignal<ScreenOrientation>(
    readWindowOrientation(),
  )

  onSettled(() => {
    if (typeof window === 'undefined') return
    const handleResize = () => {
      setDetectedOrientation(readWindowOrientation())
    }
    window.addEventListener('resize', handleResize)
    window.addEventListener('orientationchange', handleResize)
    return () => {
      window.removeEventListener('resize', handleResize)
      window.removeEventListener('orientationchange', handleResize)
    }
  })

  const orientation = createMemo<ScreenOrientation>(
    () => props.orientationOverride ?? detectedOrientation(),
  )

  const connectionStatus = createMemo<ConnectionStatus | 'idle'>(
    () => props.connection?.status() ?? 'idle',
  )

  const isOrientationMismatch = createMemo(() => {
    const req = props.requiredOrientation ?? 'any'
    return req !== 'any' && orientation() !== req
  })

  const showReconnect = createMemo(() => {
    if (props.showReconnectOverlay === false) return false
    if (!props.connection || props.loading) return false
    return true
  })

  const progressPercent = createMemo(() => normalizeProgress(props.loadingProgress))

  const rootClass = createMemo(() => {
    const classes = ['gfw-shell']
    if (props.safeArea !== false) classes.push('gfw-shell--safe-area')
    if (props.platform?.info.isEmbedded) classes.push('gfw-shell--embedded')
    if (props.platform?.info.isMobile) classes.push('gfw-shell--mobile')
    if (props.class) classes.push(props.class)
    return classes.join(' ')
  })

  const resolveMessage = (key: keyof GameShellMessages, directOverride?: string): string => {
    if (directOverride !== undefined) return directOverride
    const custom = props.messages?.[key]
    if (custom !== undefined) return custom
    const i18nKey = SHELL_MESSAGE_KEYS[key]
    if (props.i18n?.hasKey(i18nKey)) return props.i18n.t(i18nKey)
    return DEFAULT_GAME_SHELL_MESSAGES[key]
  }

  const loadingText = createMemo(() => resolveMessage('loading', props.loadingLabel))
  const orientationText = createMemo(() =>
    resolveMessage(
      props.requiredOrientation === 'portrait' ? 'rotateToPortrait' : 'rotateToLandscape',
      props.orientationLabel,
    ),
  )
  const reconnectText = createMemo(() => resolveMessage('reconnecting', props.reconnectLabel))
  const disconnectedText = createMemo(() => resolveMessage('disconnected', props.disconnectedLabel))
  const retryText = createMemo(() => resolveMessage('retry', props.retryLabel))

  return (
    <div
      class={rootClass()}
      lang={props.i18n?.locale()}
      dir={props.i18n?.dir()}
      data-platform={props.platform?.info.kind ?? 'web'}
      data-orientation={orientation()}
      data-connection={connectionStatus()}
      data-hidden={props.platform?.hidden() ? 'true' : 'false'}
    >
      <div class="gfw-shell-content">{props.children}</div>

      <Show when={props.hud}>
        <div class="gfw-shell-hud">{props.hud}</div>
      </Show>

      <Show when={props.loading}>
        <div class="gfw-shell-mask gfw-shell-mask--loading" role="status" aria-live="polite">
          {props.loadingSlot ?? (
            <div class="gfw-shell-card">
              <div class="gfw-shell-title">{loadingText()}</div>
              <progress class="gfw-shell-progress" max={100} value={progressPercent()} />
              <div class="gfw-shell-meta">{progressPercent()}%</div>
            </div>
          )}
        </div>
      </Show>

      <Show when={showReconnect() && props.connection}>
        {(conn) => (
          <ReconnectOverlay
            connection={conn()}
            class="gfw-shell-mask gfw-shell-mask--reconnect"
            reconnectLabel={reconnectText()}
            disconnectedLabel={disconnectedText()}
            retryLabel={retryText()}
            onRetry={props.onRetry}
            slot={props.reconnectSlot}
          />
        )}
      </Show>

      <Show when={isOrientationMismatch()}>
        <div class="gfw-shell-mask gfw-shell-mask--orientation" role="status" aria-live="polite">
          {props.orientationSlot ?? (
            <div class="gfw-shell-card">
              <div class="gfw-shell-title">{orientationText()}</div>
            </div>
          )}
        </div>
      </Show>
    </div>
  )
}
