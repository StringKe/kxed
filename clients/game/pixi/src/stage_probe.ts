import { gsap } from 'gsap'

export type RendererBackendKind = 'webgpu' | 'webgl'

export interface RendererProbeInput {
  userAgent?: string
  hasWebGpu?: boolean
  forceWebgl?: boolean
  webkitGtkDmaBufDisabled?: boolean
  rendererString?: string
}

export interface RendererProbeResult {
  preferred: RendererBackendKind
  fallback: RendererBackendKind
  degraded: boolean
  reason?: string
}

export interface GsapClockDriver {
  detachTicker(): void
  attachTicker(): void
  updateRoot(elapsedSeconds: number): void
}

/** 探测 WebGPU 优先与 Linux WebKitGTK / DMA-BUF 驱动降级策略，优先 WebGPU 并自动回退 WebGL2。 */
export function probeRendererPreference(input: RendererProbeInput = {}): RendererProbeResult {
  const nav = typeof navigator !== 'undefined' ? (navigator as { userAgent?: string; gpu?: unknown }) : undefined
  const win = typeof globalThis !== 'undefined'
    ? (globalThis as { __KXED_WEBVIEW_LINUX_DEGRADED__?: boolean; __KXED_RENDERER_PREF__?: RendererBackendKind })
    : undefined

  const ua = input.userAgent ?? nav?.userAgent ?? ''
  const hasWebGpu = input.hasWebGpu ?? Boolean(nav?.gpu)
  const rendererString = (input.rendererString ?? '').toLowerCase()

  if (input.forceWebgl || win?.__KXED_RENDERER_PREF__ === 'webgl') {
    return { preferred: 'webgl', fallback: 'webgl', degraded: true, reason: 'forced_webgl' }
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
      fallback: 'webgl',
      degraded: true,
      reason: softwareRaster ? 'software_raster' : 'linux_webkitgtk_dmabuf_fallback',
    }
  }

  if (!hasWebGpu && input.hasWebGpu !== undefined) {
    return { preferred: 'webgl', fallback: 'webgl', degraded: false, reason: 'webgpu_unavailable' }
  }

  return { preferred: 'webgpu', fallback: 'webgl', degraded: false }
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

export function createDefaultGsapDriver(): GsapClockDriver {
  const tickCallback = () => {
    gsap.updateRoot(gsap.ticker.time)
  }
  return {
    detachTicker() {
      gsap.ticker.remove(gsap.updateRoot)
    },
    attachTicker() {
      gsap.ticker.add(tickCallback)
    },
    updateRoot(elapsedSeconds: number) {
      gsap.updateRoot(elapsedSeconds)
    },
  }
}
