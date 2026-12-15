import { gsap } from 'gsap'
import { createRoot, createSignal, flush, type Accessor } from 'solid-js'

export interface TimelineControllerOptions {
  initialTimeScale?: number
}

/** GSAP 时间轴总控：统一管理演出倍速（Turbo）、一键收口终态与批量销毁。 */
export class TimelineController {
  private readonly timelines = new Set<gsap.core.Timeline>()
  private readonly disposeRoot: () => void
  private readonly setScaleSignal: (value: number) => void
  private currentScale: number
  private disposed = false

  readonly timeScale: Accessor<number>

  constructor(options: TimelineControllerOptions = {}) {
    const initial = options.initialTimeScale ?? 1
    if (!Number.isFinite(initial) || initial <= 0) {
      throw new RangeError(`timeScale must be a positive finite number: ${initial}`)
    }
    this.currentScale = initial

    let disposeFn = () => {}
    const state = createRoot((dispose) => {
      disposeFn = dispose
      const [timeScale, setScaleSignal] = createSignal<number>(initial)
      return { timeScale, setScaleSignal }
    })

    this.disposeRoot = disposeFn
    this.timeScale = state.timeScale
    this.setScaleSignal = state.setScaleSignal
  }

  get activeCount(): number {
    return this.timelines.size
  }

  getTimeScale(): number {
    return this.currentScale
  }

  create(vars?: gsap.TimelineVars): gsap.core.Timeline {
    const userOnComplete = vars?.onComplete
    const tl = gsap.timeline({
      ...vars,
      onComplete: (...args: unknown[]) => {
        this.timelines.delete(tl)
        userOnComplete?.(...args)
      },
    })
    return this.add(tl)
  }

  add(timeline: gsap.core.Timeline): gsap.core.Timeline {
    if (this.disposed) {
      timeline.kill()
      return timeline
    }
    timeline.timeScale(this.currentScale)
    this.timelines.add(timeline)
    return timeline
  }

  remove(timeline: gsap.core.Timeline): boolean {
    return this.timelines.delete(timeline)
  }

  setTimeScale(scale: number): void {
    if (!Number.isFinite(scale) || scale <= 0) {
      throw new RangeError(`timeScale must be a positive finite number: ${scale}`)
    }
    this.currentScale = scale
    if (!this.disposed) {
      flush(() => {
        this.setScaleSignal(scale)
      })
    }
    for (const tl of this.timelines) {
      tl.timeScale(scale)
    }
  }

  pauseAll(): void {
    for (const tl of this.timelines) {
      tl.pause()
    }
  }

  resumeAll(): void {
    for (const tl of this.timelines) {
      tl.resume()
    }
  }

  /** 将全部受控时间轴立即推进到终态（progress(1)），保留终态回调触发。 */
  skipAll(): void {
    const snapshot = Array.from(this.timelines)
    for (const tl of snapshot) {
      tl.progress(1, false)
      this.timelines.delete(tl)
    }
  }

  killAll(): void {
    const snapshot = Array.from(this.timelines)
    this.timelines.clear()
    for (const tl of snapshot) {
      tl.kill()
    }
  }

  dispose(): void {
    if (this.disposed) return
    this.disposed = true
    this.killAll()
    this.disposeRoot()
  }
}

export function createTimelineController(options?: TimelineControllerOptions): TimelineController {
  return new TimelineController(options)
}
