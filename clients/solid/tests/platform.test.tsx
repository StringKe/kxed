import { describe, expect, it, vi } from 'vitest'
import { render } from '@solidjs/web'
import { PlatformProvider, createPlatformAdapter, detectPlatform, usePlatform } from '../src/index.js'

describe('platform', () => {
  it('探测 web / pwa / iframe / tauri / capacitor / webview / unknown 宿主环境', () => {
    expect(detectPlatform({}).kind).toBe('unknown')

    const webSelf = {}
    expect(
      detectPlatform({
        window: {
          self: webSelf,
          top: webSelf,
          navigator: { userAgent: 'Mozilla/5.0 (Macintosh)' },
        },
      }),
    ).toMatchObject({ kind: 'web', isNative: false, isPwa: false, isDesktop: true, isEmbedded: false })

    expect(
      detectPlatform({
        window: {
          self: webSelf,
          top: webSelf,
          navigator: { userAgent: 'Mozilla/5.0 (iPhone)', standalone: true },
        },
      }),
    ).toMatchObject({ kind: 'pwa', isNative: false, isPwa: true, isMobile: true })

    expect(
      detectPlatform({
        window: {
          self: {},
          top: {},
          navigator: { userAgent: 'Mozilla/5.0' },
        },
      }),
    ).toMatchObject({ kind: 'iframe', isEmbedded: true })

    expect(
      detectPlatform({
        window: {
          __TAURI_INTERNALS__: {},
          navigator: { userAgent: 'Mozilla/5.0 (Macintosh)' },
        },
      }),
    ).toMatchObject({ kind: 'tauri', isNative: true, isDesktop: true })

    expect(
      detectPlatform({
        window: {
          Capacitor: { isNativePlatform: () => true, getPlatform: () => 'ios' },
        },
      }),
    ).toMatchObject({ kind: 'capacitor', isNative: true, isMobile: true, supportsTouch: true })

    expect(
      detectPlatform({
        window: {
          __kxed_ipc__: {},
          navigator: { userAgent: 'Mozilla/5.0 (Linux)' },
        },
      }),
    ).toMatchObject({ kind: 'webview', isNative: true, isDesktop: true })
  })

  it('响应式追踪安全区、前后台切换、在线状态与低内存告警', () => {
    let hidden = false
    const docHandlers = new Set<() => void>()
    const winHandlers = new Map<string, Set<(ev?: unknown) => void>>()

    const adapter = createPlatformAdapter({
      globals: {
        window: {
          __kxed_ipc__: {},
          navigator: { onLine: true, userAgent: 'Mozilla/5.0' },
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
        document: {
          get hidden() {
            return hidden
          },
          addEventListener(_type, fn) {
            docHandlers.add(fn)
          },
          removeEventListener(_type, fn) {
            docHandlers.delete(fn)
          },
        },
      },
      initialSafeArea: { top: 44 },
    })

    const memEvents: string[] = []
    const unsubMem = adapter.onLowMemory((ev) => memEvents.push(ev.source))

    expect(adapter.safeArea()).toEqual({ top: 44, right: 0, bottom: 0, left: 0 })
    adapter.updateSafeArea({ bottom: 34 })
    expect(adapter.safeArea()).toEqual({ top: 44, right: 0, bottom: 34, left: 0 })

    expect(adapter.hidden()).toBe(false)
    hidden = true
    for (const fn of docHandlers) fn()
    expect(adapter.hidden()).toBe(true)

    expect(adapter.online()).toBe(true)
    for (const fn of winHandlers.get('offline') ?? []) fn()
    expect(adapter.online()).toBe(false)
    for (const fn of winHandlers.get('online') ?? []) fn()
    expect(adapter.online()).toBe(true)

    for (const fn of winHandlers.get('lowmemory') ?? []) fn({ level: 'critical' })
    expect(adapter.lowMemory()?.source).toBe('native')
    adapter.emitLowMemory('manual')
    expect(memEvents).toEqual(['native', 'manual'])

    unsubMem()
    adapter.dispose()
    expect(docHandlers.size).toBe(0)
    expect(winHandlers.get('offline')?.size ?? 0).toBe(0)
  })

  it('usePlatform 优先复用 PlatformProvider 注入实例', () => {
    const host = document.createElement('div')
    document.body.appendChild(host)
    const custom = createPlatformAdapter({ initialSafeArea: { top: 20 } })
    const disposeSpy = vi.spyOn(custom, 'dispose')

    const Probe = () => {
      const platform = usePlatform()
      return (
        <span>
          {platform.info.kind}:{platform.safeArea().top}
        </span>
      )
    }

    const dispose = render(
      () => (
        <PlatformProvider adapter={custom}>
          <Probe />
        </PlatformProvider>
      ),
      host,
    )

    expect(host.textContent).toBe(`${custom.info.kind}:20`)
    dispose()
    expect(disposeSpy).not.toHaveBeenCalled()
    custom.dispose()
    host.remove()
  })
})
