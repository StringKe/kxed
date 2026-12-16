import { For, createSignal, onSettled } from 'solid-js'
import { render } from '@solidjs/web'
import {
  createSubAppHost,
  type SubAppHostController,
  type SubAppMessagePortLike,
  type SubAppTextDirection,
} from '@kxed/solid'

const GAME_ORIGIN = 'http://127.0.0.1:4174'

interface LogEntry {
  id: number
  text: string
}

function HostApp() {
  const [handshakeOk, setHandshakeOk] = createSignal(false)
  const [readyOk, setReadyOk] = createSignal(false)
  const [paused, setPaused] = createSignal(false)
  const [muted, setMuted] = createSignal(false)
  const [locale, setLocale] = createSignal('en-IN')
  const [notch, setNotch] = createSignal(true)
  const [lastScore, setLastScore] = createSignal<string>('none')
  const [logs, setLogs] = createSignal<LogEntry[]>([])

  let iframeEl: HTMLIFrameElement | undefined
  let hostCtrl: SubAppHostController | undefined
  let seq = 0

  const appendLog = (text: string) => {
    const id = ++seq
    setLogs((prev) => [{ id, text }, ...prev].slice(0, 30))
  }

  onSettled(() => {
    const ctrl = createSubAppHost({
      appId: 'minigame-demo',
      version: '1.0.0',
      protocolVersion: 1,
      sandboxOrigin: GAME_ORIGIN,
      hostOrigin: window.location.origin,
      permissions: [
        'lifecycle.*',
        'storage.*',
        'score.submit',
        'milestone.report',
        'session.ticket',
        'analytics.track',
        'error.report',
        'share.invoke',
      ],
      highRiskCapabilities: [],
      context: {
        locale: locale(),
        dir: 'ltr',
        regionCode: 'in',
        muted: muted(),
        safeArea: { top: 44, bottom: 34, left: 0, right: 0 },
        player: { isGuest: false, playerId: 'demo-user-1', nickname: 'DemoPlayer', avatarNo: 1 },
        launchParams: { entry: 'sandbox' },
      },
      executeSubRpc: async (name, input) => {
        appendLog(`RPC ${name}: ${JSON.stringify(input)}`)
        if (name === 'score.submit') {
          const rec = (input ?? {}) as Record<string, unknown>
          setLastScore(`${rec.score} (${rec.trustLevel})`)
          return { accepted: true }
        }
        return { ok: true }
      },
      onReady: () => {
        setReadyOk(true)
        appendLog('EVENT notify_ready')
      },
      onClose: (reason) => {
        appendLog(`EVENT close (${reason ?? 'none'})`)
      },
    })
    hostCtrl = ctrl

    const onMessage = (event: MessageEvent) => {
      if (!iframeEl?.contentWindow) return
      const ok = ctrl.handleWindowMessage(
        {
          origin: event.origin,
          source: event.source,
          data: event.data,
          ports: event.ports as unknown as readonly SubAppMessagePortLike[],
        },
        iframeEl.contentWindow,
      )
      if (ok) {
        setHandshakeOk(true)
        appendLog(`HANDSHAKE ok from ${event.origin}`)
      }
    }

    window.addEventListener('message', onMessage)
    return () => {
      window.removeEventListener('message', onMessage)
      ctrl.dispose()
    }
  })

  const switchLocale = (nextLocale: string, dir: SubAppTextDirection) => {
    setLocale(nextLocale)
    hostCtrl?.sendLifecycle({ type: 'locale_change', locale: nextLocale, dir, regionCode: 'in' })
    appendLog(`SEND locale_change ${nextLocale} (${dir})`)
  }

  const togglePause = () => {
    const next = !paused()
    setPaused(next)
    hostCtrl?.sendLifecycle({ type: next ? 'pause' : 'resume' })
    appendLog(`SEND ${next ? 'pause' : 'resume'}`)
  }

  const toggleMute = () => {
    const next = !muted()
    setMuted(next)
    hostCtrl?.sendLifecycle({ type: 'audio_change', muted: next })
    appendLog(`SEND audio_change muted=${next}`)
  }

  const toggleSafeArea = () => {
    const next = !notch()
    setNotch(next)
    const safeArea = next ? { top: 44, bottom: 34, left: 0, right: 0 } : { top: 0, bottom: 0, left: 0, right: 0 }
    hostCtrl?.sendLifecycle({ type: 'safe_area', safeArea })
    appendLog(`SEND safe_area ${JSON.stringify(safeArea)}`)
  }

  return (
    <div style={{ display: 'grid', 'grid-template-columns': '420px 1fr', gap: '16px', padding: '16px', 'min-height': '100vh', 'box-sizing': 'border-box' }}>
      <div style={{ display: 'flex', 'flex-direction': 'column', gap: '12px' }}>
        <h1 style={{ margin: 0, 'font-size': '18px' }}>kxed Minigame Host ({window.location.origin})</h1>
        <div id="host-status" style={{ padding: '12px', background: '#0f172a', 'border-radius': '8px', 'font-size': '13px', 'line-height': '1.6' }}>
          <div>Handshake: <strong data-testid="handshake">{handshakeOk() ? 'connected' : 'waiting'}</strong></div>
          <div>Game Ready: <strong data-testid="ready">{readyOk() ? 'ready' : 'loading'}</strong></div>
          <div>Locale: <strong data-testid="host-locale">{locale()}</strong></div>
          <div>Paused: <strong data-testid="host-paused">{String(paused())}</strong></div>
          <div>Host Muted: <strong data-testid="host-muted">{String(muted())}</strong></div>
          <div>Last Score: <strong data-testid="host-score">{lastScore()}</strong></div>
        </div>

        <div style={{ display: 'flex', 'flex-wrap': 'wrap', gap: '8px' }}>
          <button type="button" data-testid="btn-pause" onClick={togglePause}>
            {paused() ? 'Resume Game' : 'Pause Game'}
          </button>
          <button type="button" data-testid="btn-mute" onClick={toggleMute}>
            {muted() ? 'Unmute Host' : 'Mute Host'}
          </button>
          <button type="button" data-testid="btn-safe-area" onClick={toggleSafeArea}>
            {notch() ? 'Clear SafeArea' : 'Apply Notch SafeArea'}
          </button>
          <button type="button" data-testid="btn-lang-en" onClick={() => switchLocale('en-IN', 'ltr')}>en-IN</button>
          <button type="button" data-testid="btn-lang-hi" onClick={() => switchLocale('hi-IN', 'ltr')}>hi-IN</button>
          <button type="button" data-testid="btn-lang-ur" onClick={() => switchLocale('ur-IN', 'rtl')}>ur-IN (RTL)</button>
        </div>

        <div style={{ flex: 1, background: '#0f172a', 'border-radius': '8px', padding: '12px', overflow: 'auto', 'max-height': '420px', 'font-family': 'monospace', 'font-size': '12px' }}>
          <For each={logs()}>{(item) => <div style={{ 'margin-bottom': '4px' }}>{item.text}</div>}</For>
        </div>
      </div>

      <div style={{ display: 'flex', 'align-items': 'center', 'justify-content': 'center' }}>
        <iframe
          ref={(el) => {
            iframeEl = el
          }}
          title="minigame-frame"
          src={`${GAME_ORIGIN}/game.html`}
          sandbox="allow-scripts allow-same-origin"
          referrerpolicy="no-referrer"
          style={{ width: '390px', height: '720px', border: '2px solid #334155', 'border-radius': '16px', background: '#0f172a' }}
        />
      </div>
    </div>
  )
}

const root = document.getElementById('root')
if (root) render(() => <HostApp />, root)
