import { createSignal, onSettled } from 'solid-js'
import { render } from '@solidjs/web'
import { Container, Graphics } from 'pixi.js'
import {
  createAudioController,
  createGameBridge,
  createGameI18n,
  createMasterClock,
} from '@kxed/game-core'
import {
  createAssetBundleManager,
  createPixiStageManager,
  createViewportAdapter,
  type AssetBundleScope,
} from '@kxed/game-pixi'
import { GameShell, PixiStage } from '@kxed/game-web'
import '@kxed/game-web/styles.css'

const BOOTSTRAP_MESSAGES: Record<string, Record<string, string>> = {
  en: { title: 'Orbit Tap', 'kxed.shell.loading': 'Loading game...' },
  'hi-IN': { title: 'ऑर्बिट टैप', 'kxed.shell.loading': 'लोड हो रहा है...' },
  'ur-IN': { title: 'آربٹ ٹیپ', 'kxed.shell.loading': 'لوڈ ہو رہا ہے...' },
}

const FULL_MESSAGES: Record<string, Record<string, string>> = {
  en: {
    title: 'Orbit Tap',
    scoreLabel: 'Score: {score}',
    addScore: '+10 Score',
    submitScore: 'Submit Score',
    submitted: 'Submitted: {score}',
    paused: 'Paused',
    running: 'Running',
    'kxed.shell.loading': 'Loading game...',
  },
  'hi-IN': {
    title: 'ऑर्बिट टैप',
    scoreLabel: 'स्कोर: {score}',
    addScore: '+10 स्कोर',
    submitScore: 'स्कोर भेजें',
    submitted: 'भेजा गया: {score}',
    paused: 'रुका हुआ',
    running: 'चालू',
    'kxed.shell.loading': 'लोड हो रहा है...',
  },
  'ur-IN': {
    title: 'آربٹ ٹیپ',
    scoreLabel: 'اسکور: {score}',
    addScore: '+10 اسکور',
    submitScore: 'اسکور بھیجیں',
    submitted: 'بھیج دیا گیا: {score}',
    paused: 'رکا ہوا',
    running: 'جاری ہے',
    'kxed.shell.loading': 'لوڈ ہو رہا ہے...',
  },
}

const LOCALE_THEME_ACCENT: Record<string, number> = {
  en: 0x38bdf8,
  'hi-IN': 0xf59e0b,
  'ur-IN': 0x34d399,
}

function MinigameApp() {
  const bridge = createGameBridge({
    slug: 'minigame-demo',
    version: '1.0.0',
    protocolVersion: 1,
    expectedHostOrigins: ['http://127.0.0.1:4173'],
    handshakeTimeoutMs: 3_000,
  })
  const i18n = createGameI18n({
    initialLocale: 'en',
    messages: BOOTSTRAP_MESSAGES,
    autoLoadInitial: false,
    loader: async (tag) => FULL_MESSAGES[tag] ?? null,
  })
  const assets = createAssetBundleManager({
    backend: {
      async init() {},
      addBundle() {},
      async loadBundle<T>(bundleIds: string | string[]): Promise<T> {
        const id = Array.isArray(bundleIds) ? bundleIds[0] ?? 'locale-en' : bundleIds
        const tag = id.replace(/^locale-/, '')
        return { accent: LOCALE_THEME_ACCENT[tag] ?? LOCALE_THEME_ACCENT.en } as T
      },
      async backgroundLoadBundle() {},
      async unloadBundle() {},
    },
  })
  const clock = createMasterClock({ autoPauseOnHidden: false })
  const audio = createAudioController({
    autoSuspendOnHidden: false,
    backend: { play: () => undefined },
  })
  const viewport = createViewportAdapter({
    portrait: { width: 390, height: 720 },
    initialWidth: 390,
    initialHeight: 720,
  })

  const [loading, setLoading] = createSignal(true)
  const [progress, setProgress] = createSignal(0)
  const [score, setScore] = createSignal(0)
  const [submitStatus, setSubmitStatus] = createSignal('')
  const [ticks, setTicks] = createSignal(0)

  let worldRoot: Container | undefined
  let spinner: Graphics | undefined
  let activeLocaleScope: AssetBundleScope | undefined

  const switchLocaleWithAssets = async (nextLocale: string, dir?: 'ltr' | 'rtl') => {
    const nextScope = assets.createScope(`locale-${nextLocale}`)
    try {
      const [prepared] = await Promise.all([
        i18n.prepare(nextLocale, dir),
        nextScope.loadBundle<{ accent: number }>(`locale-${nextLocale}`),
      ])
      if (prepared.commit()) {
        const prev = activeLocaleScope
        activeLocaleScope = nextScope
        if (prev) await prev.dispose()
      } else {
        await nextScope.dispose()
      }
    } catch {
      await nextScope.dispose()
    }
  }

  onSettled(() => {
    const unsubLocale = bridge.onLocaleChange((next) => void switchLocaleWithAssets(next.locale, next.dir))
    const unbindRuntime = bridge.bindRuntime({ clock, audio, viewport })
    const unsubTick = clock.subscribe((dt) => {
      if (spinner) spinner.rotation += dt * 1.8
      setTicks((n) => n + 1)
    })

    let cancelled = false
    void (async () => {
      const ctx = await bridge.whenReady()
      if (cancelled) return
      await switchLocaleWithAssets(ctx.locale, ctx.dir)

      setProgress(0.5)
      await bridge.reportLoadingProgress(0.5)
      setProgress(1)
      await bridge.reportLoadingProgress(1)
      await bridge.loadingFinished()
      setLoading(false)

      clock.start()
      await bridge.gameplayStart({ mode: 'sandbox' })
    })()

    return () => {
      cancelled = true
      unsubLocale()
      unbindRuntime()
      unsubTick()
      void activeLocaleScope?.dispose()
      void assets.unloadAll()
      clock.dispose()
      audio.dispose()
      viewport.dispose()
      i18n.dispose()
      bridge.dispose()
    }
  })

  const handleAddScore = () => {
    setScore((prev) => prev + 10)
    audio.play('tap', { track: 'sfx' })
  }

  const handleSubmit = async () => {
    const current = score()
    const res = await bridge.submitScore({ score: current, mode: 'sandbox', durationMs: 1200 })
    setSubmitStatus(res.accepted ? i18n.t('submitted', { score: current }) : 'standalone')
  }

  return (
    <GameShell
      i18n={i18n}
      loading={loading()}
      loadingProgress={progress()}
      safeArea={true}
      hud={
        <div
          style={{
            margin: '12px 16px',
            display: 'flex',
            'flex-direction': 'column',
            gap: '8px',
            padding: '12px',
            background: 'rgba(15, 23, 42, 0.86)',
            'border-radius': '12px',
            border: '1px solid rgba(148, 163, 184, 0.28)',
          }}
        >
          <strong data-testid="game-title">{i18n.t('title')}</strong>
          <div data-testid="game-score">{i18n.t('scoreLabel', { score: score() })}</div>
          <div style={{ 'font-size': '12px', color: '#94a3b8' }}>
            <span data-testid="game-mode">{bridge.mode}</span> ·{' '}
            <span data-testid="game-locale">{i18n.locale()}</span> ·{' '}
            <span data-testid="game-dir">{i18n.dir()}</span> ·{' '}
            <span data-testid="game-state">{clock.paused() ? i18n.t('paused') : i18n.t('running')}</span> ·{' '}
            <span data-testid="game-muted">mute:{String(audio.state.hostMuted)}</span> ·{' '}
            <span data-testid="game-ticks">ticks:{ticks()}</span>
          </div>
          <div style={{ display: 'flex', gap: '8px' }}>
            <button type="button" data-testid="btn-add-score" onClick={handleAddScore}>
              {i18n.t('addScore')}
            </button>
            <button type="button" data-testid="btn-submit-score" onClick={() => void handleSubmit()}>
              {i18n.t('submitScore')}
            </button>
          </div>
          {submitStatus() ? <div data-testid="game-submit-status">{submitStatus()}</div> : null}
        </div>
      }
    >
      <div style={{ position: 'relative', width: '100%', height: '100vh', 'box-sizing': 'border-box' }}>
        <PixiStage
          mode="embedded"
          adapter={async (container, size) => {
            const canvas = document.createElement('canvas')
            canvas.className = 'gfw-stage-canvas'
            container.appendChild(canvas)

            const manager = createPixiStageManager({
              clock,
              applicationOptions: { canvas, width: size.width, height: size.height, background: 0x0f172a },
            })
            await manager.init()
            worldRoot = new Container()
            spinner = new Graphics()
              .roundRect(-55, -55, 110, 110, 20)
              .fill(0x38bdf8)
              .circle(0, -32, 12)
              .fill(0xf8fafc)
            spinner.position.set(195, 360)
            worldRoot.addChild(spinner)
            manager.stage.addChild(worldRoot)
            const unbindViewport = viewport.bindContainer(worldRoot)
            viewport.resize(size.width, size.height, bridge.safeArea())
            return {
              canvas,
              resize: (w, h, dpr) => {
                manager.application.renderer.resize(w, h, dpr)
                viewport.resize(w, h, bridge.safeArea())
              },
              destroy: () => {
                unbindViewport()
                manager.destroy(true)
              },
            }
          }}
        />
      </div>
    </GameShell>
  )
}

const root = document.getElementById('root')
if (root) render(() => <MinigameApp />, root)
