import { Application, type ApplicationOptions, type Container, type DestroyOptions } from 'pixi.js'
import { createEffect, createRoot, createSignal, flush, untrack, type Accessor } from 'solid-js'
import type { MasterClock, QualityTier } from '@kxed/game-core'
import {
  createDefaultGsapDriver,
  probeRendererPreference,
  resolveDevicePixelRatio,
  type GsapClockDriver,
  type RendererBackendKind,
  type RendererProbeInput,
  type RendererProbeResult,
} from './stage_probe.js'

export {
  probeRendererPreference,
  type GsapClockDriver,
  type RendererBackendKind,
  type RendererProbeInput,
  type RendererProbeResult,
}

export interface SpineUpdatable {
  autoUpdate: boolean
  update(dt: number): void
}

export interface PixiRendererLike {
  type?: number
  resolution: number
  width: number
  height: number
  resize(width: number, height: number, resolution?: number): void
}

function detectRendererBackendFromType(type: number | undefined, fallback: RendererBackendKind): RendererBackendKind {
  if (type === 2) return 'webgpu'
  if (type === 1) return 'webgl'
  if (type === 4) return 'canvas'
  return fallback
}

export interface PixiApplicationLike {
  readonly stage: Container
  readonly renderer: PixiRendererLike
  init(options?: Partial<ApplicationOptions>): Promise<void>
  render(): void
  destroy(rendererDestroyOptions?: boolean | { removeView?: boolean }, options?: DestroyOptions): void
}

export type StageFrameHook = (dt: number, elapsed: number) => void

export interface QualityResolutionMap {
  high: number
  medium: number
  low: number
}

export interface PixiStageManagerOptions {
  clock: MasterClock
  app?: PixiApplicationLike
  appFactory?: () => PixiApplicationLike
  gsapDriver?: GsapClockDriver
  maxResolution?: number
  devicePixelRatio?: number
  qualityResolutionMap?: Partial<QualityResolutionMap>
  applicationOptions?: Partial<ApplicationOptions>
  restoreGsapTickerOnDestroy?: boolean
  probeOptions?: RendererProbeInput
}

const DEFAULT_MAX_RESOLUTION = 2

const DEFAULT_QUALITY_RESOLUTIONS: QualityResolutionMap = {
  high: 2,
  medium: 1.5,
  low: 1,
}

/** PixiJS 8 单时钟舞台管理器：WebGPU 优先自动回退 WebGL2，按 GSAP -> Spine -> render 顺序驱动并响应画质降级。 */
export class PixiStageManager {
  private readonly clock: MasterClock
  private readonly app: PixiApplicationLike
  private readonly gsapDriver: GsapClockDriver
  private readonly maxResolution: number
  private readonly baseDpr: number
  private readonly qualityMap: QualityResolutionMap
  private readonly appOptions: Partial<ApplicationOptions>
  private readonly restoreGsapTickerOnDestroy: boolean
  private readonly probeOptions?: RendererProbeInput
  private readonly activeSpines = new Set<SpineUpdatable>()
  private readonly preRenderHooks = new Set<StageFrameHook>()

  private readonly disposeRoot: () => void
  private readonly setInitialized: (value: boolean) => void
  private readonly setResolution: (value: number) => void
  private readonly setRendererBackend: (value: RendererBackendKind) => void
  private readonly setDegraded: (value: boolean) => void

  readonly initialized: Accessor<boolean>
  readonly resolution: Accessor<number>
  readonly rendererBackend: Accessor<RendererBackendKind>
  readonly degraded: Accessor<boolean>

  private unsubClock: (() => void) | null = null
  private disposeQualityEffect: (() => void) | null = null
  private disposed = false

  constructor(options: PixiStageManagerOptions) {
    this.clock = options.clock
    this.app = options.app ?? (options.appFactory ? options.appFactory() : (new Application() as unknown as PixiApplicationLike))
    this.gsapDriver = options.gsapDriver ?? createDefaultGsapDriver()
    this.maxResolution = Math.max(1, options.maxResolution ?? DEFAULT_MAX_RESOLUTION)
    this.baseDpr = resolveDevicePixelRatio(options.devicePixelRatio)
    this.qualityMap = {
      high: options.qualityResolutionMap?.high ?? DEFAULT_QUALITY_RESOLUTIONS.high,
      medium: options.qualityResolutionMap?.medium ?? DEFAULT_QUALITY_RESOLUTIONS.medium,
      low: options.qualityResolutionMap?.low ?? DEFAULT_QUALITY_RESOLUTIONS.low,
    }
    this.appOptions = options.applicationOptions ?? {}
    this.restoreGsapTickerOnDestroy = options.restoreGsapTickerOnDestroy ?? false
    this.probeOptions = options.probeOptions

    const initialRes = this.computeResolution(this.clock.qualityTier())
    let disposeFn = () => {}
    const state = createRoot((dispose) => {
      disposeFn = dispose
      const [initialized, setInitialized] = createSignal(false)
      const [resolution, setResolution] = createSignal(initialRes)
      const [rendererBackend, setRendererBackend] = createSignal<RendererBackendKind>('webgpu')
      const [degraded, setDegraded] = createSignal(false)
      return {
        initialized,
        setInitialized,
        resolution,
        setResolution,
        rendererBackend,
        setRendererBackend,
        degraded,
        setDegraded,
      }
    })

    this.disposeRoot = disposeFn
    this.initialized = state.initialized
    this.setInitialized = state.setInitialized
    this.resolution = state.resolution
    this.setResolution = state.setResolution
    this.rendererBackend = state.rendererBackend
    this.setRendererBackend = state.setRendererBackend
    this.degraded = state.degraded
    this.setDegraded = state.setDegraded
  }

  get application(): PixiApplicationLike {
    return this.app
  }

  get stage(): Container {
    return this.app.stage
  }

  get activeSpineCount(): number {
    return this.activeSpines.size
  }

  async init(extraOptions?: Partial<ApplicationOptions>): Promise<void> {
    if (this.disposed || this.initialized()) return

    const probe = probeRendererPreference(this.probeOptions)
    const initialResolution = this.computeResolution(this.clock.qualityTier())
    const explicitPref = extraOptions?.preference ?? this.appOptions.preference
    const candidates: readonly RendererBackendKind[] = Array.isArray(explicitPref)
      ? (explicitPref as RendererBackendKind[])
      : explicitPref === 'webgpu' || explicitPref === 'webgl' || explicitPref === 'canvas'
        ? [explicitPref]
        : probe.fallbacks

    const baseOptions: Partial<ApplicationOptions> = {
      antialias: false,
      autoDensity: true,
      ...this.appOptions,
      ...extraOptions,
      autoStart: false,
      sharedTicker: false,
      resolution: initialResolution,
    }

    let lastError: unknown
    let activeBackend: RendererBackendKind | null = null
    for (let i = 0; i < candidates.length; i += 1) {
      const candidate = candidates[i]!
      try {
        await this.app.init({
          ...baseOptions,
          preference: candidate,
        })
        activeBackend = detectRendererBackendFromType(this.app.renderer?.type, candidate)
        const resolvedBackend = activeBackend
        const isDegraded = probe.degraded || i > 0 || resolvedBackend !== candidates[0]
        flush(() => {
          this.setRendererBackend(resolvedBackend)
          this.setDegraded(isDegraded)
        })
        break
      } catch (err) {
        lastError = err
        if (this.disposed) return
      }
    }

    if (!activeBackend) {
      throw lastError ?? new Error('failed to initialize PixiJS renderer')
    }

    if (this.disposed) {
      this.app.destroy(
        { removeView: true },
        { children: true, texture: true, textureSource: true },
      )
      return
    }

    flush(() => {
      this.setResolution(initialResolution)
      this.setInitialized(true)
    })
    this.gsapDriver.detachTicker()
    this.unsubClock = this.clock.subscribe((dt, elapsed) => this.stepFrame(dt, elapsed))
    this.bindQualityTierEffect()
  }

  registerSpine(spine: SpineUpdatable): () => void {
    spine.autoUpdate = false
    this.activeSpines.add(spine)
    return () => {
      this.unregisterSpine(spine)
    }
  }

  unregisterSpine(spine: SpineUpdatable): void {
    this.activeSpines.delete(spine)
  }

  addPreRenderHook(hook: StageFrameHook): () => void {
    this.preRenderHooks.add(hook)
    return () => {
      this.preRenderHooks.delete(hook)
    }
  }

  renderNow(): void {
    if (this.disposed || !this.initialized()) return
    this.app.render()
  }

  computeResolution(tier: QualityTier): number {
    const tierCap = this.qualityMap[tier]
    const capped = Math.min(this.baseDpr, this.maxResolution, tierCap)
    return Math.max(0.5, Math.round(capped * 100) / 100)
  }

  destroy(removeView = true): void {
    if (this.disposed) return
    this.disposed = true

    if (this.unsubClock) {
      this.unsubClock()
      this.unsubClock = null
    }
    if (this.disposeQualityEffect) {
      this.disposeQualityEffect()
      this.disposeQualityEffect = null
    }
    this.activeSpines.clear()
    this.preRenderHooks.clear()

    if (this.restoreGsapTickerOnDestroy) {
      this.gsapDriver.attachTicker()
    }

    if (this.initialized()) {
      flush(() => {
        this.setInitialized(false)
      })
      this.app.destroy(
        { removeView },
        { children: true, texture: true, textureSource: true },
      )
    }

    this.disposeRoot()
  }

  private stepFrame(dt: number, elapsed: number): void {
    if (this.disposed || !this.initialized()) return
    this.gsapDriver.updateRoot(elapsed)
    for (const spine of this.activeSpines) {
      spine.update(dt)
    }
    for (const hook of this.preRenderHooks) {
      hook(dt, elapsed)
    }
    this.app.render()
  }

  private bindQualityTierEffect(): void {
    createRoot((dispose) => {
      this.disposeQualityEffect = dispose
      createEffect(
        () => this.clock.qualityTier(),
        (tier) => {
          if (this.disposed || !untrack(this.initialized)) return
          const nextResolution = this.computeResolution(tier)
          if (nextResolution === untrack(this.resolution)) return
          this.applyResolution(nextResolution)
        },
      )
    })
    flush()
  }

  private applyResolution(nextResolution: number): void {
    const renderer = this.app.renderer
    const logicalWidth = renderer.width / Math.max(renderer.resolution || 1, 0.01)
    const logicalHeight = renderer.height / Math.max(renderer.resolution || 1, 0.01)
    renderer.resize(logicalWidth, logicalHeight, nextResolution)
    this.setResolution(nextResolution)
  }
}

export function createPixiStageManager(options: PixiStageManagerOptions): PixiStageManager {
  return new PixiStageManager(options)
}
