import { Show, createMemo, createSignal, onCleanup, onMount, type JSX } from 'solid-js'
import type { ConnectionStatus, GameConnection, PlatformAdapter } from '@stringke/game-framework-core'

export type ScreenOrientation = 'landscape' | 'portrait'
export type OrientationRequirement = ScreenOrientation | 'any'

export interface GameShellProps {
  connection?: Pick<GameConnection, 'status' | 'reconnectAttempt' | 'rttMs'>
  platform?: Pick<PlatformAdapter, 'info' | 'hidden' | 'safeArea'>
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

/** 统一游戏外壳：提供安全区适配、Loading 进度罩、弱网重连遮罩与横竖屏提示。 */
export function GameShell(props: GameShellProps): JSX.Element {
  const [detectedOrientation, setDetectedOrientation] = createSignal<ScreenOrientation>(
    readWindowOrientation(),
  )

  onMount(() => {
    if (typeof window === 'undefined') return
    const handleResize = () => {
      setDetectedOrientation(readWindowOrientation())
    }
    window.addEventListener('resize', handleResize)
    window.addEventListener('orientationchange', handleResize)
    onCleanup(() => {
      window.removeEventListener('resize', handleResize)
      window.removeEventListener('orientationchange', handleResize)
    })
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

  const shouldShowReconnect = createMemo(() => {
    if (props.showReconnectOverlay === false) return false
    if (!props.connection || props.loading) return false
    const status = connectionStatus()
    return status === 'reconnecting' || status === 'disconnected'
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

  const defaultOrientationText = () => {
    if (props.orientationLabel) return props.orientationLabel
    return props.requiredOrientation === 'portrait'
      ? '请将设备旋转至竖屏以继续'
      : '请将设备旋转至横屏以继续'
  }

  const reconnectMessage = () => {
    if (connectionStatus() === 'reconnecting') {
      const attempt = props.connection?.reconnectAttempt() ?? 0
      const base = props.reconnectLabel ?? '网络连接不稳定，正在重新连接'
      return attempt > 0 ? `${base}（第 ${attempt} 次）` : base
    }
    return props.disconnectedLabel ?? '连接已断开，请重试'
  }

  return (
    <div
      class={rootClass()}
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
              <div class="gfw-shell-title">{props.loadingLabel ?? '资源加载中'}</div>
              <progress class="gfw-shell-progress" max={100} value={progressPercent()} />
              <div class="gfw-shell-meta">{progressPercent()}%</div>
            </div>
          )}
        </div>
      </Show>

      <Show when={shouldShowReconnect()}>
        <div class="gfw-shell-mask gfw-shell-mask--reconnect" role="alert" aria-live="assertive">
          {props.reconnectSlot ?? (
            <div class="gfw-shell-card">
              <div class="gfw-shell-title">{reconnectMessage()}</div>
              <Show when={connectionStatus() === 'disconnected' && props.onRetry}>
                <button
                  type="button"
                  class="gfw-button gfw-button--primary"
                  onClick={() => props.onRetry?.()}
                >
                  {props.retryLabel ?? '重新连接'}
                </button>
              </Show>
            </div>
          )}
        </div>
      </Show>

      <Show when={isOrientationMismatch()}>
        <div class="gfw-shell-mask gfw-shell-mask--orientation" role="status" aria-live="polite">
          {props.orientationSlot ?? (
            <div class="gfw-shell-card">
              <div class="gfw-shell-title">{defaultOrientationText()}</div>
            </div>
          )}
        </div>
      </Show>
    </div>
  )
}
