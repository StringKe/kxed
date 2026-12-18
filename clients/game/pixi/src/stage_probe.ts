import { gsap } from 'gsap'

export type RendererBackendKind = 'webgpu' | 'webgl' | 'canvas'

export interface RendererProbeInput {
  userAgent?: string
  hasWebGpu?: boolean
  forceWebgl?: boolean
  forceCanvas?: boolean
  webkitGtkDmaBufDisabled?: boolean
  rendererString?: string
}

export interface RendererProbeResult {
  preferred: RendererBackendKind
  fallback: RendererBackendKind
  fallbacks: readonly RendererBackendKind[]
  degraded: boolean
  reason?: string
}

export interface GsapClockDriver {
  detachTicker(): void
  attachTicker(): void
  updateRoot(elapsedSeconds: number): void
}

/** 探测 WebGPU -> WebGL2 -> Canvas 降级链与 Linux WebKitGTK / DMA-BUF 驱动策略。 */
export function probeRendererPreference(input: RendererProbeInput = {}): RendererProbeResult {
  const nav = typeof navigator !== 'undefined' ? (navigator as { userAgent?: string; gpu?: unknown }) : undefined
  const win = typeof globalThis !== 'undefined'
    ? (globalThis as { __KXED_WEBVIEW_LINUX_DEGRADED__?: boolean; __KXED_RENDERER_PREF__?: RendererBackendKind })
    : undefined

  const ua = input.userAgent ?? nav?.userAgent ?? ''
  const hasWebGpu = input.hasWebGpu ?? Boolean(nav?.gpu)
  const rendererString = (input.rendererString ?? '').toLowerCase()

  if (input.forceCanvas || win?.__KXED_RENDERER_PREF__ === 'canvas') {
    return {
      preferred: 'canvas',
      fallback: 'canvas',
      fallbacks: ['canvas'],
      degraded: true,
      reason: 'forced_canvas',
    }
  }

  if (input.forceWebgl || win?.__KXED_RENDERER_PREF__ === 'webgl') {
    return {
      preferred: 'webgl',
      fallback: 'canvas',
      fallbacks: ['webgl', 'canvas'],
      degraded: true,
      reason: 'forced_webgl',
    }
  }

  const isLinux = /linux/i.test(ua) && !/android/i.test(ua)
  const isWebKitGtk = /webkitgtk|epiphany|kxed-webview/i.test(ua)
  const softwareRaster = /llvmpipe|swiftshader|softpipe|swrast/.test(rendererString)
  if (
    input.webkitGtkDmaBufDisabled ||
    win?.__KXED_WEBVIEW_LINUX_DEGRADED__ ||
    (isLinux && isWebKitGtk) ||
    softwareRaster
  ) {
    return {
      preferred: 'webgl',
      fallback: 'canvas',
      fallbacks: ['webgl', 'canvas'],
      degraded: true,
      reason: softwareRaster ? 'software_raster' : 'linux_webkitgtk_dmabuf_fallback',
    }
  }

  if (!hasWebGpu && input.hasWebGpu !== undefined) {
    return {
      preferred: 'webgl',
      fallback: 'canvas',
      fallbacks: ['webgl', 'canvas'],
      degraded: false,
      reason: 'webgpu_unavailable',
    }
  }

  return {
    preferred: 'webgpu',
    fallback: 'webgl',
    fallbacks: ['webgpu', 'webgl', 'canvas'],
    degraded: false,
  }
}

export function resolveDevicePixelRatio(override?: number): number {
  if (override !== undefined && Number.isFinite(override) && override > 0) {
    return override
  }
  const host = globalThis as { devicePixelRatio?: number }
  if (typeof host.devicePixelRatio === 'number' && host.devicePixelRatio > 0) {
    return host.devicePixelRatio
  }
  return 1
}

export function detectRendererBackendFromType(
  type: number | undefined,
  fallback: RendererBackendKind,
): RendererBackendKind {
  if (type === 2) return 'webgpu'
  if (type === 1) return 'webgl'
  if (type === 4) return 'canvas'
  return fallback
}

const tickCallback = () => {
  gsap.updateRoot(gsap.ticker.time)
}

// GSAP ticker 是全局的：按已摘除的驱动数计数，首个摘除、最后一个恢复，多舞台并存时不会被提前加回。
let detachedDrivers = 0

export function createDefaultGsapDriver(): GsapClockDriver {
  return {
    detachTicker() {
      if (detachedDrivers++ === 0) gsap.ticker.remove(gsap.updateRoot)
    },
    attachTicker() {
      if (detachedDrivers > 0 && --detachedDrivers === 0) gsap.ticker.add(tickCallback)
    },
    updateRoot(elapsedSeconds: number) {
      gsap.updateRoot(elapsedSeconds)
    },
  }
}
