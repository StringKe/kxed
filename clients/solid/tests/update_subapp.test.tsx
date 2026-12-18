import { describe, expect, it, vi } from 'vitest'
import { MessageChannel as NodeMessageChannel } from 'node:worker_threads'
import {
  RpcError,
  createSubAppBridge,
  createSubAppHost,
  notifyReady,
  resetBootReadyStateForTests,
  subAppTransport,
  useAppUpdate,
  type NativeKxedSubAppGlobal,
  type SubAppMessagePortLike,
} from '../src/index.js'
import { createPortClient } from '../src/subapp_port.js'

describe('notifyReady & useAppUpdate', () => {
  it('在 Tauri / Capacitor / kxed-webview 宿主发送启动健康信号并注销残留 SW', async () => {
    resetBootReadyStateForTests()
    const unregister = vi.fn(async () => true)
    const tauriInvoke = vi.fn(async () => undefined)

    const resTauri = await notifyReady({
      globals: {
        window: {
          __TAURI_INTERNALS__: { invoke: tauriInvoke },
          navigator: {
            serviceWorker: {
              getRegistrations: async () => [{ unregister }],
            },
          },
        },
      },
    })
    expect(resTauri).toEqual({ ok: true, host: 'tauri', unregisteredWorkers: 1 })
    expect(tauriInvoke).toHaveBeenCalledWith('kxed_updater_notify_ready', {})
    expect(unregister).toHaveBeenCalledTimes(1)

    resetBootReadyStateForTests()
    const webviewSend = vi.fn()
    const resWebview = await notifyReady({
      globals: {
        window: {
          __kxed_ipc__: { send: webviewSend },
        },
      },
    })
    expect(resWebview.host).toBe('webview')
    expect(webviewSend).toHaveBeenCalledWith(expect.objectContaining({ type: 'ota_notify_ready' }))
  })

  it('useAppUpdate 统一处理 PWA SW waiting 激活与 vite:preloadError 软刷新恢复', async () => {
    const posted: unknown[] = []
    const reload = vi.fn()
    const listeners = new Map<string, Set<(ev: unknown) => void>>()
    const swListeners = new Map<string, Set<() => void>>()
    const storage = new Map<string, string>()

    const update = useAppUpdate({
      globals: {
        window: {
          navigator: {
            serviceWorker: {
              getRegistrations: async () => [
                {
                  waiting: {
                    postMessage: (msg) => posted.push(msg),
                  },
                },
              ],
              addEventListener(type, fn) {
                let s = swListeners.get(type)
                if (!s) {
                  s = new Set()
                  swListeners.set(type, s)
                }
                s.add(fn)
              },
              removeEventListener(type, fn) {
                swListeners.get(type)?.delete(fn)
              },
            },
          },
          location: { reload },
          sessionStorage: {
            getItem: (k) => storage.get(k) ?? null,
            setItem: (k, v) => {
              storage.set(k, v)
            },
          },
          addEventListener(type, fn) {
            let s = listeners.get(type)
            if (!s) {
              s = new Set()
              listeners.set(type, s)
            }
            s.add(fn)
          },
          removeEventListener(type, fn) {
            listeners.get(type)?.delete(fn)
          },
        },
      },
    })

    const found = await update.checkForUpdate()
    expect(found).toEqual({ kind: 'sw-waiting' })
    expect(update.status()).toBe('ready')

    await update.applyUpdate()
    expect(posted).toEqual([{ type: 'SKIP_WAITING' }])

    for (const fn of swListeners.get('controllerchange') ?? []) fn()
    expect(reload).toHaveBeenCalledTimes(1)

    // 触发 vite:preloadError 自动软刷新，且受防循环节流保护
    const preventDefault = vi.fn()
    for (const fn of listeners.get('vite:preloadError') ?? []) fn({ preventDefault })
    expect(preventDefault).toHaveBeenCalledTimes(1)
    expect(update.preloadError()).toBe(true)
    expect(reload).toHaveBeenCalledTimes(2)

    // 短时间内再次触发不会无限循环 reload
    for (const fn of listeners.get('vite:preloadError') ?? []) fn({ preventDefault })
    expect(reload).toHaveBeenCalledTimes(2)

    update.dispose()
  })
})

describe('useAppUpdate preloadError 防循环', () => {
  it('sessionStorage 抛错时不刷新页面，避免资源持续缺失时无限刷新', () => {
    const reload = vi.fn()
    const listeners = new Map<string, Set<(ev: unknown) => void>>()
    const update = useAppUpdate({
      globals: {
        window: {
          location: { reload },
          sessionStorage: {
            getItem: () => {
              throw new Error('denied')
            },
            setItem: () => {
              throw new Error('denied')
            },
          },
          addEventListener(type, fn) {
            let s = listeners.get(type)
            if (!s) {
              s = new Set()
              listeners.set(type, s)
            }
            s.add(fn)
          },
          removeEventListener(type, fn) {
            listeners.get(type)?.delete(fn)
          },
        },
      },
    })
    for (const fn of listeners.get('vite:preloadError') ?? []) fn({ preventDefault: vi.fn() })
    expect(update.preloadError()).toBe(true)
    expect(reload).not.toHaveBeenCalled()
    update.dispose()
  })
})

describe('createPortClient', () => {
  it('dispose 结束等待中的流读取', async () => {
    const port: SubAppMessagePortLike = { postMessage: () => {} }
    const client = createPortClient(port, 1000)
    const { frames } = await client.transport.stream('feed.sub', {}, {})
    const pending = frames.next()
    client.dispose()
    const result = await pending
    expect(result.value).toEqual({ kind: 'done' })
  })
})

describe('SubApp Bridge & Host Sandbox', () => {
  it('适配原生冻结 window.$kxedSubApp 走受限通道', async () => {
    const nativeGlobal = Object.freeze<NativeKxedSubAppGlobal>({
      appId: 'mini-dice',
      version: '1.0.0',
      capabilities: ['auth.profile_readonly', 'game.bet'],
      safeArea: { top: 44, bottom: 34 },
      call: async (name, input) => ({ name, input }),
      requestPayment: async (order) => ({ paid: true, order }),
    })

    const bridge = createSubAppBridge({ nativeBridge: nativeGlobal })
    expect(bridge.mode).toBe('native')
    expect(bridge.appId).toBe('mini-dice')
    expect(bridge.safeArea().top).toBe(44)
    expect(await bridge.transport.call('game.bet', { amount: 10 }, {})).toEqual({
      name: 'game.bet',
      input: { amount: 10 },
    })
    expect(await bridge.requestPayment({ sku: 'coin' })).toEqual({ paid: true, order: { sku: 'coin' } })
    bridge.dispose()

    const directTransport = subAppTransport({ nativeBridge: nativeGlobal })
    expect(await directTransport.call('auth.profile_readonly', {}, {})).toEqual({
      name: 'auth.profile_readonly',
      input: {},
    })
  })

  it('沙箱 iframe MessageChannel 严格校验同源隔离、Origin 校验与 ACL 权限白名单', async () => {
    expect(() =>
      createSubAppHost({
        appId: 'mini-app',
        sandboxOrigin: 'https://app.example.com',
        hostOrigin: 'https://app.example.com',
        permissions: ['profile.read'],
        executeSubRpc: async () => ({}),
      }),
    ).toThrow(/must be distinct/)

    const channel = new NodeMessageChannel()
    const confirmedCapabilities: string[] = []

    const host = createSubAppHost({
      appId: 'mini-app',
      sandboxOrigin: 'https://mini-app.sandbox.example.com',
      hostOrigin: 'https://app.example.com',
      permissions: ['profile.read', 'payment.request'],
      executeSubRpc: async (name, input) => ({ ok: true, name, input }),
      onConfirmCapability: async (cap) => {
        confirmedCapabilities.push(cap)
        return cap === 'payment.request'
      },
    })

    // 校验错误 origin 的握手会被拒绝
    const fakeIframeWindow = { postMessage: vi.fn() }
    expect(
      host.handleWindowMessage(
        {
          origin: 'https://evil.example.com',
          source: fakeIframeWindow,
          data: { channel: 'kxed_sub_rpc', type: 'handshake_init', appId: 'mini-app' },
          ports: [channel.port1 as unknown as SubAppMessagePortLike],
        },
        fakeIframeWindow,
      ),
    ).toBe(false)

    host.attachPort(channel.port1 as unknown as SubAppMessagePortLike)
    const bridge = createSubAppBridge({
      appId: 'mini-app',
      port: channel.port2 as unknown as SubAppMessagePortLike,
    })

    expect(bridge.mode).toBe('iframe')
    expect(await bridge.transport.call('profile.read', { id: 1 }, {})).toEqual({
      ok: true,
      name: 'profile.read',
      input: { id: 1 },
    })

    // 未授权的宿主接口（如 system.admin）必须被 ACL 拦截返回 403
    await expect(bridge.transport.call('system.admin', {}, {})).rejects.toSatisfy(
      (err: unknown) => err instanceof RpcError && err.status === 403 && err.code === 'subapp_permission_denied',
    )

    // 高危支付能力经过主壳确认后允许执行
    expect(await bridge.requestPayment({ amount: 50 })).toEqual({
      ok: true,
      name: 'payment.request',
      input: { amount: 50 },
    })
    expect(confirmedCapabilities).toEqual(['payment.request'])

    bridge.dispose()
    host.dispose()
  })
})
