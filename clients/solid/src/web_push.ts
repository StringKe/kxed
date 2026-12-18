import { createRoot, createSignal, getOwner, onCleanup, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'

export type WebPushPermission = 'default' | 'granted' | 'denied' | 'unsupported'

/** 端到端对齐后端 `kxed::plugins::notify::WebPushSubscription` 的扁平 JSON 契约。 */
export interface WebPushSubscriptionPayload {
  endpoint: string
  p256dh: string
  auth: string
}

export interface PushSubscriptionLike {
  readonly endpoint: string
  getKey?(name: 'p256dh' | 'auth'): ArrayBuffer | null
  toJSON?(): {
    endpoint?: string
    keys?: {
      p256dh?: string
      auth?: string
    }
  }
  unsubscribe(): Promise<boolean>
}

export interface PushManagerLike {
  getSubscription(): Promise<PushSubscriptionLike | null>
  subscribe(options: {
    userVisibleOnly: boolean
    applicationServerKey?: BufferSource | null
  }): Promise<PushSubscriptionLike>
}

export interface PushServiceWorkerRegistrationLike {
  pushManager?: PushManagerLike
}

export interface NotificationStaticLike {
  readonly permission: string
  requestPermission(): Promise<string>
}

export interface PermissionStatusLike {
  readonly state: string
  addEventListener?: (type: string, listener: () => void) => void
  removeEventListener?: (type: string, listener: () => void) => void
}

export interface WebPushWindowLike {
  PushManager?: unknown
  Notification?: NotificationStaticLike
  navigator?: {
    serviceWorker?: {
      ready?: Promise<PushServiceWorkerRegistrationLike>
      getRegistration?: () => Promise<PushServiceWorkerRegistrationLike | undefined>
    }
    permissions?: {
      query(descriptor: { name: string }): Promise<PermissionStatusLike>
    }
  }
}

export interface UseWebPushOptions {
  window?: WebPushWindowLike
  registration?: () => Promise<PushServiceWorkerRegistrationLike | null | undefined>
  /** 初始化时是否自动读取已有订阅（默认 `true`）。 */
  autoRefresh?: boolean
}

export interface WebPushState {
  readonly supported: boolean
  readonly permission: Accessor<WebPushPermission>
  readonly subscription: Accessor<WebPushSubscriptionPayload | null>
  readonly subscribing: Accessor<boolean>
  readonly error: Accessor<unknown>
  refresh(): Promise<WebPushSubscriptionPayload | null>
  requestPermission(): Promise<WebPushPermission>
  subscribe(overrideVapidPublicKey?: string): Promise<WebPushSubscriptionPayload>
  unsubscribe(): Promise<boolean>
  dispose(): void
}

function normalizeBase64Url(input: string): string {
  return input.trim().replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '')
}

/** 将 Base64URL 编码的 VAPID 公钥转换为 `PushManager.subscribe` 所需的 `Uint8Array`。 */
export function urlBase64ToUint8Array(base64Url: string): Uint8Array<ArrayBuffer> {
  const cleaned = normalizeBase64Url(base64Url)
  if (!cleaned || !/^[A-Za-z0-9_-]+$/.test(cleaned)) {
    throw new Error('Invalid VAPID Base64URL public key')
  }
  const padLen = (4 - (cleaned.length % 4)) % 4
  const base64 = cleaned.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat(padLen)
  let raw: string
  if (typeof atob === 'function') {
    raw = atob(base64)
  } else {
    raw = Buffer.from(base64, 'base64').toString('binary')
  }
  const buffer = new ArrayBuffer(raw.length)
  const out = new Uint8Array(buffer)
  for (let i = 0; i < raw.length; i += 1) {
    out[i] = raw.charCodeAt(i)
  }
  return out
}

/** 将二进制公钥/密钥字节编码为无填充 Base64URL 字符串。 */
export function uint8ArrayToUrlBase64(bytes: Uint8Array): string {
  let binary = ''
  for (const byte of bytes) {
    binary += String.fromCharCode(byte)
  }
  const base64 = typeof btoa === 'function' ? btoa(binary) : Buffer.from(bytes).toString('base64')
  return normalizeBase64Url(base64)
}

function readSubKey(sub: PushSubscriptionLike, name: 'p256dh' | 'auth', fromJson?: string): string {
  if (fromJson) return normalizeBase64Url(fromJson)
  const key = sub.getKey?.(name)
  return key ? uint8ArrayToUrlBase64(new Uint8Array(key)) : ''
}

/** 将浏览器 `PushSubscription` 规范化为后端 `WebPushSubscription` 所需的 `{ endpoint, p256dh, auth }`。 */
export function serializePushSubscription(sub: PushSubscriptionLike): WebPushSubscriptionPayload {
  const json = sub.toJSON?.()
  const endpoint = json?.endpoint ?? sub.endpoint
  const p256dh = readSubKey(sub, 'p256dh', json?.keys?.p256dh)
  const auth = readSubKey(sub, 'auth', json?.keys?.auth)
  if (!endpoint || !p256dh || !auth) {
    throw new Error('PushSubscription is missing endpoint, p256dh, or auth key')
  }
  return { endpoint, p256dh, auth }
}

function readPermission(win: WebPushWindowLike | undefined, supported: boolean): WebPushPermission {
  if (!supported || !win?.Notification) return 'unsupported'
  const raw = win.Notification.permission
  if (raw === 'granted' || raw === 'denied' || raw === 'default') return raw
  return 'default'
}

function mapPermissionState(state: string): WebPushPermission {
  if (state === 'granted') return 'granted'
  if (state === 'denied') return 'denied'
  return 'default'
}

/** Web Push 客户端订阅钩子：管理通知权限、VAPID Base64URL 解码与 `PushManager` 订阅/退订，输出对齐 `WebPushChannel`。 */
export function useWebPush(
  vapidPublicKey: string | Accessor<string | null | undefined>,
  options: UseWebPushOptions = {},
): WebPushState {
  const win =
    options.window ??
    (typeof window !== 'undefined' ? (window as unknown as WebPushWindowLike) : undefined)
  const supported = Boolean(
    win?.Notification &&
      (win.PushManager !== undefined || options.registration !== undefined) &&
      (win.navigator?.serviceWorker || options.registration),
  )

  let disposeRoot = () => {}
  let disposed = false
  let cleanupPermStatus: (() => void) | null = null

  const resolveVapidKey = (overrideKey?: string): string => {
    const key =
      overrideKey ?? (typeof vapidPublicKey === 'function' ? vapidPublicKey() : vapidPublicKey)
    if (!key || !key.trim()) {
      throw new Error('VAPID public key is required to subscribe to Web Push')
    }
    return key
  }

  const resolveRegistration = async (): Promise<PushServiceWorkerRegistrationLike> => {
    if (options.registration) {
      const reg = await options.registration()
      if (reg?.pushManager) return reg
    }
    const sw = win?.navigator?.serviceWorker
    // 未注册 Service Worker 时 ready 永不结束，必须先确认存在注册再等待。
    if (sw?.getRegistration) {
      const found = await sw.getRegistration()
      if (found?.pushManager) return found
      if (!found) throw new Error('Active Service Worker with PushManager is unavailable')
    }
    if (sw?.ready) {
      const reg = await sw.ready
      if (reg?.pushManager) return reg
    }
    throw new Error('Active Service Worker with PushManager is unavailable')
  }

  const state = createRoot((rootDispose) => {
    disposeRoot = rootDispose
    const [permission, setPermission] = createSignal<WebPushPermission>(
      readPermission(win, supported),
    )
    const [subscription, setSubscription] = createSignal<WebPushSubscriptionPayload | null>(null)
    const [subscribing, setSubscribing] = createSignal(false)
    const [error, setError] = createSignal<unknown>(null)

    if (supported && win?.navigator?.permissions?.query) {
      void win.navigator.permissions
        .query({ name: 'notifications' })
        .then((permStatus) => {
          if (disposed) return
          const onChange = () => {
            if (!disposed) {
              flushWrite(() => setPermission(mapPermissionState(permStatus.state)))
            }
          }
          permStatus.addEventListener?.('change', onChange)
          cleanupPermStatus = () => permStatus.removeEventListener?.('change', onChange)
        })
        .catch(() => {})
    }

    const refresh = async (): Promise<WebPushSubscriptionPayload | null> => {
      if (disposed || !supported) return null
      flushWrite(() => {
        setPermission(readPermission(win, supported))
      })
      try {
        const reg = await resolveRegistration()
        const current = await reg.pushManager!.getSubscription()
        const payload = current ? serializePushSubscription(current) : null
        if (!disposed) {
          flushWrite(() => setSubscription(payload))
        }
        return payload
      } catch (err) {
        if (!disposed) {
          flushWrite(() => setError(err))
        }
        return null
      }
    }

    const requestPermission = async (): Promise<WebPushPermission> => {
      if (!supported || !win?.Notification) return 'unsupported'
      const result = await win.Notification.requestPermission()
      const next = mapPermissionState(result)
      if (!disposed) {
        flushWrite(() => setPermission(next))
      }
      return next
    }

    const subscribe = async (
      overrideVapidPublicKey?: string,
    ): Promise<WebPushSubscriptionPayload> => {
      if (!supported) {
        const err = new Error('Web Push is not supported in this browser')
        flushWrite(() => setError(err))
        throw err
      }
      flushWrite(() => {
        setSubscribing(true)
        setError(null)
      })
      try {
        let perm = readPermission(win, supported)
        if (perm === 'default') {
          perm = await requestPermission()
        } else if (!disposed) {
          flushWrite(() => setPermission(perm))
        }
        if (perm !== 'granted') {
          throw new Error(`Notification permission is ${perm}`)
        }
        const applicationServerKey = urlBase64ToUint8Array(resolveVapidKey(overrideVapidPublicKey))
        const reg = await resolveRegistration()
        const rawSub = await reg.pushManager!.subscribe({
          userVisibleOnly: true,
          applicationServerKey,
        })
        const payload = serializePushSubscription(rawSub)
        if (!disposed) {
          flushWrite(() => setSubscription(payload))
        }
        return payload
      } catch (err) {
        if (!disposed) {
          flushWrite(() => setError(err))
        }
        throw err
      } finally {
        if (!disposed) {
          flushWrite(() => setSubscribing(false))
        }
      }
    }

    const unsubscribe = async (): Promise<boolean> => {
      if (!supported) return false
      flushWrite(() => setError(null))
      try {
        const reg = await resolveRegistration()
        const existing = await reg.pushManager!.getSubscription()
        if (!existing) {
          if (!disposed) flushWrite(() => setSubscription(null))
          return false
        }
        const ok = await existing.unsubscribe()
        if (ok && !disposed) {
          flushWrite(() => setSubscription(null))
        }
        return ok
      } catch (err) {
        if (!disposed) flushWrite(() => setError(err))
        throw err
      }
    }

    if (supported && options.autoRefresh !== false) {
      void refresh()
    }

    const dispose = () => {
      if (disposed) return
      disposed = true
      cleanupPermStatus?.()
      cleanupPermStatus = null
      disposeRoot()
    }

    return {
      supported,
      permission,
      subscription,
      subscribing,
      error,
      refresh,
      requestPermission,
      subscribe,
      unsubscribe,
      dispose,
    }
  })

  if (getOwner()) {
    onCleanup(() => state.dispose())
  }

  return state
}
