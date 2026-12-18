import { createRoot, createSignal, flush, type Accessor } from 'solid-js'
import { createDocumentVisibilitySource, type PlatformAdapter, type VisibilitySource } from '@kxed/solid'

export type QualityTier = 'high' | 'medium' | 'low'

export type FrameCallback = (nowMs: number) => void

export interface FrameScheduler {
  requestFrame(callback: FrameCallback): number
  cancelFrame(handle: number): void
  now(): number
}

export type TickListener = (dt: number, elapsed: number) => void

export interface MasterClockOptions {
  scheduler?: FrameScheduler
  maxDt?: number
  sampleWindow?: number
  lowFpsThreshold?: number
  mediumFpsThreshold?: number
  hysteresisFps?: number
  platform?: Pick<PlatformAdapter, 'visibility' | 'onLowMemory'>
  visibility?: VisibilitySource
  autoPauseOnHidden?: boolean
  autoDegradeOnLowMemory?: boolean
  initialTier?: QualityTier
}

interface GlobalTimerHost {
  requestAnimationFrame?: (callback: FrameCallback) => number
  cancelAnimationFrame?: (handle: number) => void
  setTimeout?: (callback: () => void, ms: number) => number
  clearTimeout?: (handle: number) => void
  performance?: { now(): number }
}

function createDefaultScheduler(): FrameScheduler {
  const host = globalThis as unknown as GlobalTimerHost
  const now = (): number => (host.performance ? host.performance.now() : Date.now())

  if (typeof host.requestAnimationFrame === 'function' && typeof host.cancelAnimationFrame === 'function') {
    const raf = host.requestAnimationFrame.bind(host)
    const caf = host.cancelAnimationFrame.bind(host)
    return {
      requestFrame: (callback) => raf(callback),
      cancelFrame: (handle) => caf(handle),
      now,
    }
  }

  return {
    requestFrame: (callback) => {
      if (typeof host.setTimeout === 'function') {
        return host.setTimeout(() => callback(now()), 16)
      }
      callback(now())
      return 0
    },
    cancelFrame: (handle) => {
      host.clearTimeout?.(handle)
    },
    now,
  }
}

/** 统一主时钟：按秒数 dt 驱动 60/90/120fps 一致流速，内置 FPS 降级，并订阅 @kxed/solid PlatformAdapter 切后台挂起与低内存降级。 */
export class MasterClock {
  private readonly scheduler: FrameScheduler
  private readonly maxDt: number
  private readonly sampleWindow: number
  private readonly lowFpsThreshold: number
  private readonly mediumFpsThreshold: number
  private readonly hysteresisFps: number
  private readonly listeners = new Set<TickListener>()
  private readonly disposeRoot: () => void
  private readonly visibility: VisibilitySource
  private readonly autoPause: boolean
  private readonly unsubVisibility: () => void
  private readonly unsubLowMemory: () => void

  private readonly setRunning: (value: boolean) => void
  private readonly setPaused: (value: boolean) => void
  private readonly setFps: (value: number) => void
  private readonly setTier: (value: QualityTier) => void
  private readonly setElapsed: (value: number) => void

  readonly running: Accessor<boolean>
  readonly paused: Accessor<boolean>
  readonly fps: Accessor<number>
  readonly qualityTier: Accessor<QualityTier>
  readonly elapsed: Accessor<number>

  private frameHandle: number | null = null
  private lastTimestampMs: number | null = null
  private elapsedSeconds = 0
  private sampleFrames = 0
  private sampleSeconds = 0
  private pausedByVisibility = false
  private disposed = false

  constructor(options: MasterClockOptions = {}) {
    this.scheduler = options.scheduler ?? createDefaultScheduler()
    this.maxDt = options.maxDt ?? 0.1
    this.sampleWindow = Math.max(1, options.sampleWindow ?? 30)
    this.lowFpsThreshold = options.lowFpsThreshold ?? 30
    this.mediumFpsThreshold = options.mediumFpsThreshold ?? 50
    this.hysteresisFps = options.hysteresisFps ?? 5

    let disposeFn = () => {}
    const signals = createRoot((dispose) => {
      disposeFn = dispose
      const [running, setRunning] = createSignal(false)
      const [paused, setPaused] = createSignal(false)
      const [fps, setFps] = createSignal(60)
      const [qualityTier, setTier] = createSignal<QualityTier>(options.initialTier ?? 'high')
      const [elapsed, setElapsed] = createSignal(0)
      return { running, setRunning, paused, setPaused, fps, setFps, qualityTier, setTier, elapsed, setElapsed }
    })

    this.disposeRoot = disposeFn
    this.running = signals.running
    this.setRunning = signals.setRunning
    this.paused = signals.paused
    this.setPaused = signals.setPaused
    this.fps = signals.fps
    this.setFps = signals.setFps
    this.qualityTier = signals.qualityTier
    this.setTier = signals.setTier
    this.elapsed = signals.elapsed
    this.setElapsed = signals.setElapsed

    const visibility = options.visibility ?? options.platform?.visibility ?? createDocumentVisibilitySource()
    const autoPause = options.autoPauseOnHidden ?? true
    this.visibility = visibility
    this.autoPause = autoPause
    this.unsubVisibility = autoPause
      ? visibility.subscribe((hidden) => this.handleVisibilityChange(hidden))
      : () => {}

    const autoDegrade = options.autoDegradeOnLowMemory ?? true
    this.unsubLowMemory =
      autoDegrade && options.platform?.onLowMemory
        ? options.platform.onLowMemory(() => {
            this.setQualityTier('low')
          })
        : () => {}
  }

  start(): void {
    if (this.disposed || this.running()) return
    if (this.autoPause && this.visibility.isHidden()) {
      this.pausedByVisibility = true
      this.lastTimestampMs = null
      flush(() => {
        this.setRunning(true)
        this.setPaused(true)
      })
      return
    }
    this.pausedByVisibility = false
    this.lastTimestampMs = null
    flush(() => {
      this.setRunning(true)
      this.setPaused(false)
    })
    this.scheduleNext()
  }

  stop(): void {
    if (!this.running()) return
    this.cancelScheduled()
    this.pausedByVisibility = false
    this.lastTimestampMs = null
    flush(() => {
      this.setRunning(false)
      this.setPaused(false)
    })
  }

  pause(): void {
    if (!this.running() || this.paused()) return
    this.cancelScheduled()
    this.lastTimestampMs = null
    flush(() => {
      this.setPaused(true)
    })
  }

  resume(): void {
    if (!this.running() || !this.paused()) return
    this.pausedByVisibility = false
    this.lastTimestampMs = null
    flush(() => {
      this.setPaused(false)
    })
    this.scheduleNext()
  }

  subscribe(listener: TickListener): () => void {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  setQualityTier(tier: QualityTier): void {
    this.sampleFrames = 0
    this.sampleSeconds = 0
    flush(() => {
      this.setTier(tier)
    })
  }

  dispose(): void {
    if (this.disposed) return
    this.stop()
    this.unsubVisibility()
    this.unsubLowMemory()
    this.listeners.clear()
    this.disposed = true
    this.disposeRoot()
  }

  private handleVisibilityChange(hidden: boolean): void {
    if (!this.running()) return
    if (hidden && !this.paused()) {
      this.pausedByVisibility = true
      this.pause()
      return
    }
    if (!hidden && this.pausedByVisibility) {
      this.pausedByVisibility = false
      this.resume()
    }
  }

  private scheduleNext(): void {
    if (this.frameHandle !== null || !this.running() || this.paused()) return
    this.frameHandle = this.scheduler.requestFrame((nowMs) => this.onFrame(nowMs))
  }

  private cancelScheduled(): void {
    if (this.frameHandle === null) return
    this.scheduler.cancelFrame(this.frameHandle)
    this.frameHandle = null
  }

  private onFrame(nowMs: number): void {
    this.frameHandle = null
    if (!this.running() || this.paused()) return

    if (this.lastTimestampMs === null) {
      this.lastTimestampMs = nowMs
      this.scheduleNext()
      return
    }

    const rawDt = Math.max(0, (nowMs - this.lastTimestampMs) / 1000)
    this.lastTimestampMs = nowMs

    // 采样用钳制后的间隔：一次长卡顿不应把画质档位降到最低。
    const clampedDt = Math.min(rawDt, this.maxDt)
    // 监听器抛错也要排下一帧，否则 running() 仍为 true 而时钟无法重启。
    try {
      if (clampedDt > 0) {
        this.recordFpsSample(clampedDt)
        this.elapsedSeconds += clampedDt
        flush(() => {
          this.setElapsed(this.elapsedSeconds)
        })
        for (const listener of this.listeners) {
          listener(clampedDt, this.elapsedSeconds)
        }
      }
    } finally {
      this.scheduleNext()
    }
  }

  private recordFpsSample(rawDt: number): void {
    this.sampleFrames += 1
    this.sampleSeconds += rawDt
    if (this.sampleFrames < this.sampleWindow) return

    const avgFps = this.sampleSeconds > 0 ? this.sampleFrames / this.sampleSeconds : 60
    this.sampleFrames = 0
    this.sampleSeconds = 0
    flush(() => {
      this.setFps(Math.round(avgFps * 10) / 10)
      this.evaluateQualityTier(avgFps)
    })
  }

  private evaluateQualityTier(avgFps: number): void {
    const current = this.qualityTier()
    if (avgFps < this.lowFpsThreshold) {
      if (current !== 'low') this.setTier('low')
      return
    }
    if (avgFps < this.mediumFpsThreshold) {
      if (current === 'high') this.setTier('medium')
      else if (current === 'low' && avgFps >= this.lowFpsThreshold + this.hysteresisFps) {
        this.setTier('medium')
      }
      return
    }
    if (current === 'medium' && avgFps >= this.mediumFpsThreshold + this.hysteresisFps) {
      this.setTier('high')
    } else if (current === 'low' && avgFps >= this.mediumFpsThreshold + this.hysteresisFps) {
      this.setTier('high')
    }
  }
}

export function createMasterClock(options?: MasterClockOptions): MasterClock {
  return new MasterClock(options)
}
