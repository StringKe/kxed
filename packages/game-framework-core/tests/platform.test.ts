import { describe, expect, it } from 'vitest'
import { createPlatformAdapter, detectPlatform } from '../src/index.js'

describe('platform', () => {
  it('detects web, iframe, tauri, capacitor, and unknown environments', () => {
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
    ).toMatchObject({ kind: 'web', isDesktop: true, isEmbedded: false })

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
    ).toMatchObject({ kind: 'tauri', isDesktop: true })

    expect(
      detectPlatform({
        window: {
          Capacitor: { isNativePlatform: () => true, getPlatform: () => 'ios' },
        },
      }),
    ).toMatchObject({ kind: 'capacitor', isMobile: true, supportsTouch: true })
  })

  it('tracks safe area updates and document visibility changes reactively', () => {
    let hidden = false
    const handlers = new Set<() => void>()
    const adapter = createPlatformAdapter({
      globals: {
        document: {
          get hidden() {
            return hidden
          },
          addEventListener(_type, fn) {
            handlers.add(fn)
          },
          removeEventListener(_type, fn) {
            handlers.delete(fn)
          },
        },
      },
      initialSafeArea: { top: 44 },
    })

    expect(adapter.safeArea()).toEqual({ top: 44, right: 0, bottom: 0, left: 0 })
    adapter.updateSafeArea({ bottom: 34 })
    expect(adapter.safeArea()).toEqual({ top: 44, right: 0, bottom: 34, left: 0 })

    expect(adapter.hidden()).toBe(false)
    hidden = true
    for (const fn of handlers) fn()
    expect(adapter.hidden()).toBe(true)

    adapter.dispose()
    expect(handlers.size).toBe(0)
  })
})
