import { describe, expect, it, vi } from 'vitest'
import { createSignal, flush } from 'solid-js'
import { render } from '@solidjs/web'
import {
  UpdateBanner,
  createPlatformAdapter,
  detectDisplayMode,
  detectOs,
  detectPlatform,
  serializePushSubscription,
  uint8ArrayToUrlBase64,
  urlBase64ToUint8Array,
  useAppUpdate,
  usePwaInstall,
  useWebPush,
  type AppUpdateState,
  type AvailableUpdateInfo,
  type BeforeInstallPromptEventLike,
  type MediaQueryListLike,
  type PushSubscriptionLike,
  type ServiceWorkerLike,
  type ServiceWorkerRegistrationLike,
  type UpdateStatus,
} from '../src/index.js'

function createMockMatchMedia(initialMatched: Set<string>) {
  const listeners = new Map<string, Set<() => void>>()
  const matchMedia = (query: string): MediaQueryListLike => ({
    get matches() {
      return initialMatched.has(query)
    },
    addEventListener(_type, fn) {
      let set = listeners.get(query)
      if (!set) {
        set = new Set()
        listeners.set(query, set)
      }
      set.add(fn)
    },
    removeEventListener(_type, fn) {
      listeners.get(query)?.delete(fn)
    },
  })
  const trigger = (query: string) => {
    for (const fn of listeners.get(query) ?? []) fn()
  }
  const listenerCount = () => {
    let total = 0
    for (const set of listeners.values()) total += set.size
    return total
  }
  return { matchMedia, trigger, listenerCount }
}

describe('PlatformInfo OS & dynamic display-mode', () => {
  it('识别各操作系统家族（含 iPadOS 桌面 UA）与扩展 display-mode / TWA', () => {
    expect(detectOs({ navigator: { userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_4)' } })).toBe('ios')
    expect(detectOs({ navigator: { userAgent: 'Mozilla/5.0 (Macintosh)', maxTouchPoints: 5 } })).toBe('ios')
    expect(detectOs({ navigator: { userAgent: 'Mozilla/5.0 (Linux; Android 15)' } })).toBe('android')
    expect(detectOs({ navigator: { userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)' } })).toBe('macos')
    expect(detectOs({ navigator: { userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' } })).toBe('windows')
    expect(detectOs({ navigator: { userAgent: 'Mozilla/5.0 (X11; Linux x86_64)' } })).toBe('linux')
    expect(detectOs({})).toBe('unknown')

    const twa = detectPlatform({
      window: { navigator: { userAgent: 'Mozilla/5.0 (Linux; Android 15)' } },
      document: { referrer: 'android-app://com.example.twa' },
    })
    expect(twa).toMatchObject({ kind: 'pwa', os: 'android', displayMode: 'twa', isPwa: true, isTwa: true })

    const minimal = detectPlatform({
      window: {
        navigator: { userAgent: 'Mozilla/5.0 (Linux; Android 15)' },
        matchMedia: (q) => ({ matches: q === '(display-mode: minimal-ui)' }),
      },
    })
    expect(minimal).toMatchObject({ kind: 'pwa', displayMode: 'minimal-ui', isPwa: true, isTwa: false })

    const wco = detectDisplayMode({
      window: {
        matchMedia: (q) => ({ matches: q === '(display-mode: window-controls-overlay)' }),
      },
    })
    expect(wco).toBe('window-controls-overlay')
  })

  it('PlatformAdapter 动态响应 matchMedia display-mode 切换并在 dispose 后清理监听', () => {
    const matched = new Set<string>()
    const mq = createMockMatchMedia(matched)
    const adapter = createPlatformAdapter({
      globals: {
        window: {
          navigator: { userAgent: 'Mozilla/5.0 (Macintosh)' },
          matchMedia: mq.matchMedia,
        },
      },
    })

    expect(adapter.info.os).toBe('macos')
    expect(adapter.displayMode()).toBe('browser')
    expect(mq.listenerCount()).toBe(4)

    matched.add('(display-mode: standalone)')
    mq.trigger('(display-mode: standalone)')
    expect(adapter.displayMode()).toBe('standalone')

    matched.add('(display-mode: window-controls-overlay)')
    mq.trigger('(display-mode: window-controls-overlay)')
    expect(adapter.displayMode()).toBe('window-controls-overlay')

    adapter.dispose()
    expect(mq.listenerCount()).toBe(0)
  })
})

describe('useAppUpdate SW auto-watch & UpdateBanner', () => {
  it('自动监听 updatefound 与 installing.statechange 并支持切前台与定时 reg.update()', async () => {
    vi.useFakeTimers()
    try {
      const regListeners = new Map<string, Set<() => void>>()
      const workerListeners = new Map<string, Set<() => void>>()
      const docListeners = new Set<() => void>()
      let hidden = true
      let swController: unknown = null

      const installingWorker: ServiceWorkerLike = {
        state: 'installing',
        postMessage: vi.fn(),
        addEventListener(type, fn) {
          let set = workerListeners.get(type)
          if (!set) {
            set = new Set()
            workerListeners.set(type, set)
          }
          set.add(fn)
        },
        removeEventListener(type, fn) {
          workerListeners.get(type)?.delete(fn)
        },
      }

      const updateSpy = vi.fn(async () => {})
      const reg: ServiceWorkerRegistrationLike = {
        installing: null,
        waiting: null,
        update: updateSpy,
        addEventListener(type, fn) {
          let set = regListeners.get(type)
          if (!set) {
            set = new Set()
            regListeners.set(type, set)
          }
          set.add(fn)
        },
        removeEventListener(type, fn) {
          regListeners.get(type)?.delete(fn)
        },
      }

      const appUpdate = useAppUpdate({
        checkIntervalMs: 5_000,
        globals: {
          window: {
            navigator: {
              serviceWorker: {
                get controller() {
                  return swController
                },
                getRegistrations: async () => [reg],
              },
            },
          },
          document: {
            get hidden() {
              return hidden
            },
            addEventListener(_type, fn) {
              docListeners.add(fn as () => void)
            },
            removeEventListener(_type, fn) {
              docListeners.delete(fn as () => void)
            },
          },
        },
      })

      await Promise.resolve()
      await Promise.resolve()

      // 首次安装（无 controller）时不误报 sw-waiting
      reg.installing = installingWorker
      for (const fn of regListeners.get('updatefound') ?? []) fn()
      installingWorker.state = 'installed'
      for (const fn of workerListeners.get('statechange') ?? []) fn()
      expect(appUpdate.status()).toBe('idle')

      // 有 controller 时进入 installed 自动置 sw-waiting + ready
      swController = { state: 'activated' }
      for (const fn of workerListeners.get('statechange') ?? []) fn()
      expect(appUpdate.status()).toBe('ready')
      expect(appUpdate.updateInfo()).toEqual({ kind: 'sw-waiting' })

      // 切回前台触发 reg.update()
      hidden = false
      for (const fn of docListeners) fn()
      await Promise.resolve()
      expect(updateSpy).toHaveBeenCalledTimes(1)

      // 定时触发 reg.update()
      await vi.advanceTimersByTimeAsync(5_000)
      expect(updateSpy).toHaveBeenCalledTimes(2)

      appUpdate.dispose()
      expect(regListeners.get('updatefound')?.size ?? 0).toBe(0)
      expect(workerListeners.get('statechange')?.size ?? 0).toBe(0)
      expect(docListeners.size).toBe(0)
    } finally {
      vi.useRealTimers()
    }
  })

  it('UpdateBanner 支持 downloading/error/storeUrl 与 i18n 文案注入', () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const [status, setStatus] = createSignal<UpdateStatus>('downloading')
    const [info, setInfo] = createSignal<AvailableUpdateInfo | null>({
      kind: 'native-runtime',
      storeUrl: 'https://apps.example.com/download',
    })
    const [progress] = createSignal(42)
    const [error] = createSignal<unknown>(new Error('network'))
    const applyUpdate = vi.fn(async () => {})
    const dismiss = vi.fn()

    const mockUpdate: Pick<AppUpdateState, 'status' | 'updateInfo' | 'applyUpdate' | 'dismiss' | 'progress' | 'error'> = {
      status,
      updateInfo: info,
      progress,
      error,
      applyUpdate,
      dismiss,
    }

    const dispose = render(
      () => (
        <UpdateBanner
          update={mockUpdate}
          messages={{
            downloading: 'Updating',
            error: 'Update failed',
            actionRetry: 'Retry now',
            actionOpenStore: 'Open Store',
            nativeRuntimeRequired: 'Upgrade App',
            dismiss: 'Later',
          }}
        />
      ),
      host,
    )

    expect(host.textContent).toContain('Updating 42%')
    const dlButton = host.querySelector('button') as HTMLButtonElement
    expect(dlButton.disabled).toBe(true)

    flush(() => setStatus('ready'))
    const link = host.querySelector('a') as HTMLAnchorElement
    expect(link).not.toBeNull()
    expect(link.href).toBe('https://apps.example.com/download')
    expect(link.textContent).toBe('Open Store')

    // 拒绝不安全的 javascript: storeUrl
    flush(() => setInfo({ kind: 'native-runtime', storeUrl: 'javascript:alert(1)' }))
    expect(host.querySelector('a')).toBeNull()

    flush(() => setStatus('error'))
    expect(host.textContent).toContain('Update failed')
    const retryBtn = host.querySelector('button') as HTMLButtonElement
    expect(retryBtn.textContent).toBe('Retry now')
    retryBtn.click()
    expect(applyUpdate).toHaveBeenCalledTimes(1)

    dispose()
    host.remove()
  })
})

describe('usePwaInstall', () => {
  it('捕获 beforeinstallprompt、执行 promptInstall 并响应 appinstalled 与 display-mode 变化', async () => {
    const winHandlers = new Map<string, Set<(ev?: unknown) => void>>()
    const matched = new Set<string>()
    const mq = createMockMatchMedia(matched)
    const onInstalled = vi.fn()

    const pwa = usePwaInstall({
      onInstalled,
      globals: {
        window: {
          navigator: { userAgent: 'Mozilla/5.0 (Linux; Android 15)' },
          matchMedia: mq.matchMedia,
          addEventListener(type, fn) {
            let set = winHandlers.get(type)
            if (!set) {
              set = new Set()
              winHandlers.set(type, set)
            }
            set.add(fn)
          },
          removeEventListener(type, fn) {
            winHandlers.get(type)?.delete(fn)
          },
        },
      },
    })

    expect(pwa.canInstall()).toBe(false)
    expect(pwa.installed()).toBe(false)
    expect(pwa.os).toBe('android')
    expect(await pwa.promptInstall()).toBe('unavailable')

    const preventDefault = vi.fn()
    const prompt = vi.fn(async () => {})
    const event: BeforeInstallPromptEventLike = {
      platforms: ['web'],
      preventDefault,
      prompt,
      userChoice: Promise.resolve({ outcome: 'accepted', platform: 'web' }),
    }
    for (const fn of winHandlers.get('beforeinstallprompt') ?? []) fn(event)
    expect(preventDefault).toHaveBeenCalledTimes(1)
    expect(pwa.canInstall()).toBe(true)

    const outcome = await pwa.promptInstall()
    expect(prompt).toHaveBeenCalledTimes(1)
    expect(outcome).toBe('accepted')
    expect(pwa.canInstall()).toBe(false)
    expect(pwa.installed()).toBe(true)
    expect(pwa.outcome()).toBe('accepted')

    for (const fn of winHandlers.get('appinstalled') ?? []) fn()
    expect(onInstalled).toHaveBeenCalledTimes(1)

    pwa.dispose()
    expect(winHandlers.get('beforeinstallprompt')?.size ?? 0).toBe(0)
    expect(winHandlers.get('appinstalled')?.size ?? 0).toBe(0)
    expect(mq.listenerCount()).toBe(0)
  })
})

describe('useWebPush', () => {
  it('转换 Base64URL VAPID 公钥、订阅/退订并输出对齐后端 WebPushSubscription 的扁平 JSON', async () => {
    const rawKey = new Uint8Array(65)
    rawKey[0] = 0x04
    for (let i = 1; i < 65; i += 1) rawKey[i] = i
    const vapidB64 = uint8ArrayToUrlBase64(rawKey)
    const decoded = urlBase64ToUint8Array(vapidB64)
    expect(Array.from(decoded)).toEqual(Array.from(rawKey))
    expect(() => urlBase64ToUint8Array('not valid!@#')).toThrow()

    const authBytes = new Uint8Array(16).fill(7)
    const authB64 = uint8ArrayToUrlBase64(authBytes)
    const mockSub: PushSubscriptionLike = {
      endpoint: 'https://push.example.com/sub/1',
      toJSON: () => ({
        endpoint: 'https://push.example.com/sub/1',
        keys: { p256dh: vapidB64, auth: authB64 },
      }),
      unsubscribe: vi.fn(async () => true),
    }
    expect(serializePushSubscription(mockSub)).toEqual({
      endpoint: 'https://push.example.com/sub/1',
      p256dh: vapidB64,
      auth: authB64,
    })

    // 也支持仅实现 getKey() 的 PushSubscription
    const keyOnlySub: PushSubscriptionLike = {
      endpoint: 'https://push.example.com/sub/2',
      getKey: (name) => (name === 'p256dh' ? rawKey.buffer : authBytes.buffer),
      unsubscribe: vi.fn(async () => true),
    }
    expect(serializePushSubscription(keyOnlySub)).toEqual({
      endpoint: 'https://push.example.com/sub/2',
      p256dh: vapidB64,
      auth: authB64,
    })

    let currentSub: PushSubscriptionLike | null = null
    let perm: 'default' | 'granted' | 'denied' = 'default'
    const subscribeSpy = vi.fn(async (opts: { userVisibleOnly: boolean; applicationServerKey?: BufferSource | null }) => {
      expect(opts.userVisibleOnly).toBe(true)
      expect(opts.applicationServerKey).toBeInstanceOf(Uint8Array)
      currentSub = mockSub
      return mockSub
    })

    const push = useWebPush(vapidB64, {
      autoRefresh: false,
      window: {
        PushManager: {},
        Notification: {
          get permission() {
            return perm
          },
          requestPermission: vi.fn(async () => {
            perm = 'granted'
            return perm
          }),
        },
        navigator: {
          serviceWorker: {
            ready: Promise.resolve({
              pushManager: {
                getSubscription: async () => currentSub,
                subscribe: subscribeSpy,
              },
            }),
          },
        },
      },
    })

    expect(push.supported).toBe(true)
    expect(push.permission()).toBe('default')

    const payload = await push.subscribe()
    expect(subscribeSpy).toHaveBeenCalledTimes(1)
    expect(push.permission()).toBe('granted')
    expect(payload).toEqual({
      endpoint: 'https://push.example.com/sub/1',
      p256dh: vapidB64,
      auth: authB64,
    })
    expect(push.subscription()).toEqual(payload)

    const unsubbed = await push.unsubscribe()
    expect(unsubbed).toBe(true)
    expect(push.subscription()).toBeNull()

    push.dispose()

    // 不支持的宿主安全降级
    const unsupported = useWebPush(vapidB64, { window: {} })
    expect(unsupported.supported).toBe(false)
    expect(unsupported.permission()).toBe('unsupported')
    await expect(unsupported.subscribe()).rejects.toThrow(/not supported/)
    unsupported.dispose()
  })

  it('未注册 Service Worker 时 subscribe 直接失败，不会等待永不结束的 ready', async () => {
    const push = useWebPush('AQAB', {
      autoRefresh: false,
      window: {
        PushManager: {},
        Notification: { permission: 'granted', requestPermission: async () => 'granted' },
        navigator: {
          serviceWorker: {
            ready: new Promise(() => {}),
            getRegistration: async () => undefined,
          },
        },
      },
    })
    await expect(push.subscribe()).rejects.toThrow(/Service Worker/)
    push.dispose()
  })
})
