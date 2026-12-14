import type { SpineUpdatable } from './stage.js'

export interface ObjectPoolOptions<T> {
  create: () => T
  reset?: (item: T) => void
  destroy?: (item: T) => void
  initialSize?: number
  maxSize?: number
}

/** 通用对象池：支持预热、借还、容量上限控制与全量销毁。 */
export class ObjectPool<T> {
  private readonly factory: () => T
  private readonly resetFn?: (item: T) => void
  private readonly destroyFn?: (item: T) => void
  private readonly maxSize: number
  private readonly idle: T[] = []
  private readonly active = new Set<T>()

  constructor(options: ObjectPoolOptions<T>) {
    this.factory = options.create
    this.resetFn = options.reset
    this.destroyFn = options.destroy
    this.maxSize = Math.max(0, options.maxSize ?? Number.POSITIVE_INFINITY)
    if (options.initialSize && options.initialSize > 0) {
      this.prewarm(options.initialSize)
    }
  }

  get availableCount(): number {
    return this.idle.length
  }

  get activeCount(): number {
    return this.active.size
  }

  prewarm(count: number): void {
    const target = Math.min(Math.max(0, Math.floor(count)), this.maxSize)
    while (this.idle.length < target) {
      const item = this.factory()
      this.resetFn?.(item)
      this.idle.push(item)
    }
  }

  acquire(): T {
    const item = this.idle.pop() ?? this.factory()
    this.active.add(item)
    return item
  }

  release(item: T): boolean {
    if (!this.active.delete(item)) return false
    this.resetFn?.(item)
    if (this.idle.length < this.maxSize) {
      this.idle.push(item)
    } else {
      this.destroyFn?.(item)
    }
    return true
  }

  drain(): void {
    while (this.idle.length > 0) {
      const item = this.idle.pop()
      if (item !== undefined) {
        this.destroyFn?.(item)
      }
    }
  }

  destroyAll(): void {
    this.drain()
    for (const item of this.active) {
      this.destroyFn?.(item)
    }
    this.active.clear()
  }
}

export interface SpineTrackEntryLike {
  timeScale: number
  mixDuration: number
  listener: {
    complete?: () => void
    interrupt?: () => void
    dispose?: () => void
    end?: () => void
  } | null
}

export interface SpineLike extends SpineUpdatable {
  visible: boolean
  parent?: { removeChild(child: unknown): unknown } | null
  state: {
    setAnimation(trackIndex: number, animationName: string, loop: boolean): SpineTrackEntryLike
    clearTracks(): void
    clearTrack(trackIndex: number): void
  }
  skeleton: {
    setToSetupPose(): void
  }
  destroy(options?: unknown): void
}

export interface SpinePlayOptions {
  trackIndex?: number
  loop?: boolean
  timeScale?: number
  mixDuration?: number
}

export interface SpinePlayResult {
  completed: boolean
  interrupted: boolean
}

export interface SpinePlayHandle {
  readonly promise: Promise<SpinePlayResult>
  interrupt(): void
}

export interface SpinePoolOptions<TSpine extends SpineLike = SpineLike> {
  create: () => TSpine
  initialSize?: number
  maxSize?: number
  onActivate?: (spine: TSpine) => void
  onDeactivate?: (spine: TSpine) => void
}

/** Spine 4.2 专用对象池：强制关闭 autoUpdate 纳入统一主时钟，并提供可打断的 Promise 播放接口。 */
export class SpinePool<TSpine extends SpineLike = SpineLike> {
  private readonly pool: ObjectPool<TSpine>
  private readonly onActivate?: (spine: TSpine) => void
  private readonly onDeactivate?: (spine: TSpine) => void
  private readonly activeSpines = new Set<TSpine>()
  private readonly activeHandles = new Map<TSpine, Set<() => void>>()

  constructor(options: SpinePoolOptions<TSpine>) {
    this.onActivate = options.onActivate
    this.onDeactivate = options.onDeactivate
    this.pool = new ObjectPool<TSpine>({
      create: () => {
        const spine = options.create()
        spine.autoUpdate = false
        return spine
      },
      reset: (spine) => {
        spine.autoUpdate = false
        spine.state.clearTracks()
        spine.skeleton.setToSetupPose()
        spine.visible = false
        spine.parent?.removeChild(spine)
      },
      destroy: (spine) => {
        spine.state.clearTracks()
        spine.destroy({ children: true })
      },
      initialSize: options.initialSize,
      maxSize: options.maxSize,
    })
  }

  get availableCount(): number {
    return this.pool.availableCount
  }

  get activeCount(): number {
    return this.pool.activeCount
  }

  prewarm(count: number): void {
    this.pool.prewarm(count)
  }

  acquire(): TSpine {
    const spine = this.pool.acquire()
    spine.autoUpdate = false
    spine.visible = true
    this.activeSpines.add(spine)
    this.onActivate?.(spine)
    return spine
  }

  release(spine: TSpine): boolean {
    this.interruptAll(spine)
    if (this.activeSpines.delete(spine)) {
      this.onDeactivate?.(spine)
    }
    return this.pool.release(spine)
  }

  play(spine: TSpine, animationName: string, options: SpinePlayOptions = {}): SpinePlayHandle {
    const trackIndex = options.trackIndex ?? 0
    const loop = options.loop ?? false
    const entry = spine.state.setAnimation(trackIndex, animationName, loop)
    if (options.timeScale !== undefined) {
      entry.timeScale = options.timeScale
    }
    if (options.mixDuration !== undefined) {
      entry.mixDuration = options.mixDuration
    }

    let settled = false
    let resolvePromise: (result: SpinePlayResult) => void = () => {}

    const promise = new Promise<SpinePlayResult>((resolve) => {
      resolvePromise = resolve
    })

    const cleanup = () => {
      entry.listener = null
      this.activeHandles.get(spine)?.delete(interrupt)
    }

    const settle = (result: SpinePlayResult) => {
      if (settled) return
      settled = true
      cleanup()
      resolvePromise(result)
    }

    const interrupt = () => {
      if (settled) return
      spine.state.clearTrack(trackIndex)
      settle({ completed: false, interrupted: true })
    }

    entry.listener = {
      complete: () => {
        if (!loop) {
          settle({ completed: true, interrupted: false })
        }
      },
      interrupt: () => settle({ completed: false, interrupted: true }),
      dispose: () => settle({ completed: false, interrupted: true }),
    }

    let handles = this.activeHandles.get(spine)
    if (!handles) {
      handles = new Set()
      this.activeHandles.set(spine, handles)
    }
    handles.add(interrupt)

    return { promise, interrupt }
  }

  interruptAll(spine: TSpine): void {
    const handles = this.activeHandles.get(spine)
    if (!handles) return
    for (const cancel of Array.from(handles)) {
      cancel()
    }
    this.activeHandles.delete(spine)
  }

  destroyAll(): void {
    for (const spine of Array.from(this.activeSpines)) {
      this.interruptAll(spine)
      this.activeSpines.delete(spine)
      this.onDeactivate?.(spine)
    }
    this.pool.destroyAll()
  }
}

export function createObjectPool<T>(options: ObjectPoolOptions<T>): ObjectPool<T> {
  return new ObjectPool(options)
}

export function createSpinePool<TSpine extends SpineLike = SpineLike>(
  options: SpinePoolOptions<TSpine>,
): SpinePool<TSpine> {
  return new SpinePool(options)
}
