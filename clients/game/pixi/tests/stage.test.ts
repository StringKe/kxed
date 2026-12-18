import { Container, type ApplicationOptions } from 'pixi.js'
import { describe, expect, it } from 'vitest'
import {
  createMasterClock,
  type FrameCallback,
  type FrameScheduler,
} from '@kxed/game-core'
import {
  createPixiStageManager,
  probeRendererPreference,
  type GsapClockDriver,
  type PixiApplicationLike,
  type SpineUpdatable,
} from '../src/index.js'

class ManualScheduler implements FrameScheduler {
  private nowMs = 0
  private nextId = 1
  private callbacks = new Map<number, FrameCallback>()

  requestFrame(callback: FrameCallback): number {
    const id = this.nextId++
    this.callbacks.set(id, callback)
    return id
  }

  cancelFrame(handle: number): void {
    this.callbacks.delete(handle)
  }

  now(): number {
    return this.nowMs
  }

  step(deltaMs: number): void {
    this.nowMs += deltaMs
    const pending = Array.from(this.callbacks.entries())
    this.callbacks.clear()
    for (const [, cb] of pending) {
      cb(this.nowMs)
    }
  }
}

interface MockAppContext {
  app: PixiApplicationLike
  initCalls: Array<Partial<ApplicationOptions> | undefined>
  resizeCalls: Array<{ width: number; height: number; resolution?: number }>
  renderCount: () => number
  destroyed: () => boolean
}

function createMockApp(
  events: string[],
  failBackends: ReadonlySet<string> = new Set(),
  initialSize: { width: number; height: number; resolution?: number } = {
    width: 1080,
    height: 1920,
    resolution: 2,
  },
): MockAppContext {
  const stage = new Container()
  const initCalls: Array<Partial<ApplicationOptions> | undefined> = []
  const resizeCalls: Array<{ width: number; height: number; resolution?: number }> = []
  let renders = 0
  let isDestroyed = false

  const renderer = {
    resolution: initialSize.resolution ?? 2,
    width: initialSize.width,
    height: initialSize.height,
    resize(width: number, height: number, resolution?: number) {
      resizeCalls.push({ width, height, resolution })
      if (resolution !== undefined) {
        renderer.resolution = resolution
      }
      renderer.width = width
      renderer.height = height
    },
  }

  const app: PixiApplicationLike = {
    stage,
    renderer,
    async init(options) {
      initCalls.push(options)
      if (typeof options?.preference === 'string' && failBackends.has(options.preference)) {
        throw new Error(`${options.preference} adapter unavailable`)
      }
      if (options?.resolution !== undefined) {
        renderer.resolution = options.resolution
      }
    },
    render() {
      renders += 1
      events.push('render')
    },
    destroy() {
      isDestroyed = true
      events.push('app.destroy')
    },
  }

  return {
    app,
    initCalls,
    resizeCalls,
    renderCount: () => renders,
    destroyed: () => isDestroyed,
  }
}

describe('probeRendererPreference', () => {
  it('默认 WebGPU 优先，并在 Linux WebKitGTK / 软件光栅下触发降级到 WebGL2', () => {
    expect(probeRendererPreference({ userAgent: 'Mozilla/5.0 (Macintosh)', hasWebGpu: true })).toMatchObject({
      preferred: 'webgpu',
      degraded: false,
    })

    expect(
      probeRendererPreference({
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 WebKitGTK/2.44',
        hasWebGpu: true,
      }),
    ).toMatchObject({
      preferred: 'webgl',
      degraded: true,
      reason: 'linux_webkitgtk_dmabuf_fallback',
    })

    expect(
      probeRendererPreference({
        userAgent: 'Mozilla/5.0',
        hasWebGpu: true,
        rendererString: 'llvmpipe (LLVM 17.0.6, 256 bits)',
      }),
    ).toMatchObject({
      preferred: 'webgl',
      degraded: true,
      reason: 'software_raster',
    })
  })
})

describe('PixiStageManager', () => {
  it('关闭 autoStart 并按 GSAP -> Spine -> preRenderHook -> render 顺序驱动每帧', async () => {
    const events: string[] = []
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    const mock = createMockApp(events)

    const gsapDriver: GsapClockDriver = {
      detachTicker: () => events.push('gsap.detach'),
      attachTicker: () => events.push('gsap.attach'),
      updateRoot: (elapsed) => events.push(`gsap.updateRoot:${elapsed.toFixed(3)}`),
    }

    const stage = createPixiStageManager({
      clock,
      app: mock.app,
      gsapDriver,
      devicePixelRatio: 3,
      maxResolution: 2,
      probeOptions: { userAgent: 'Mozilla/5.0 (Macintosh)', hasWebGpu: true },
    })

    await stage.init()
    expect(mock.initCalls).toHaveLength(1)
    expect(mock.initCalls[0]).toMatchObject({
      preference: 'webgpu',
      antialias: false,
      autoStart: false,
      sharedTicker: false,
      resolution: 2,
    })
    expect(stage.rendererBackend()).toBe('webgpu')

    const spine: SpineUpdatable = {
      autoUpdate: true,
      update: (dt) => events.push(`spine.update:${dt.toFixed(3)}`),
    }
    const unregSpine = stage.registerSpine(spine)
    expect(spine.autoUpdate).toBe(false)

    stage.addPreRenderHook((dt) => events.push(`hook:${dt.toFixed(3)}`))

    clock.start()
    scheduler.step(0)
    scheduler.step(16)

    expect(events).toEqual([
      'gsap.detach',
      'gsap.updateRoot:0.016',
      'spine.update:0.016',
      'hook:0.016',
      'render',
    ])

    unregSpine()
    expect(stage.activeSpineCount).toBe(0)

    stage.destroy()
    expect(mock.destroyed()).toBe(true)
    clock.dispose()
  })

  it('支持 WebGPU -> WebGL2 -> Canvas 三级自动降级并在异步销毁时清理上下文', async () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    const mock = createMockApp([], new Set(['webgpu', 'webgl']))

    const stage = createPixiStageManager({
      clock,
      app: mock.app,
      gsapDriver: {
        detachTicker: () => {},
        attachTicker: () => {},
        updateRoot: () => {},
      },
      probeOptions: { userAgent: 'Mozilla/5.0 (Macintosh)', hasWebGpu: true },
    })

    await stage.init()
    expect(mock.initCalls.map((c) => c?.preference)).toEqual(['webgpu', 'webgl', 'canvas'])
    expect(stage.rendererBackend()).toBe('canvas')
    expect(stage.degraded()).toBe(true)

    stage.destroy()
    expect(mock.destroyed()).toBe(true)

    // 验证异步 init 未完成前调用 destroy 仍释放已创建的上下文
    let releaseInit!: () => void
    const pendingEvents: string[] = []
    const pendingMock = createMockApp(pendingEvents)
    pendingMock.app.init = () =>
      new Promise<void>((resolve) => {
        releaseInit = resolve
      })
    const stage2 = createPixiStageManager({
      clock,
      app: pendingMock.app,
      gsapDriver: {
        detachTicker: () => pendingEvents.push('detach'),
        attachTicker: () => pendingEvents.push('attach'),
        updateRoot: () => {},
      },
    })
    const initPromise = stage2.init()
    stage2.destroy()
    releaseInit()
    await initPromise
    expect(pendingMock.destroyed()).toBe(true)
    // 初始化没完成就销毁：从没摘过 ticker，也不能恢复
    expect(pendingEvents).not.toContain('detach')
    expect(pendingEvents).not.toContain('attach')

    clock.dispose()
  })

  it('resolution=2 时响应 MasterClock 的 QualityTier 切换并按逻辑尺寸 resize', async () => {
    const events: string[] = []
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false, initialTier: 'high' })
    const mock = createMockApp(events, new Set(), { width: 1080, height: 1920, resolution: 2 })

    const stage = createPixiStageManager({
      clock,
      app: mock.app,
      gsapDriver: {
        detachTicker: () => {},
        attachTicker: () => {},
        updateRoot: () => {},
      },
      devicePixelRatio: 3,
      maxResolution: 2,
      probeOptions: { hasWebGpu: true },
    })

    await stage.init()
    expect(stage.resolution()).toBe(2)

    clock.setQualityTier('medium')
    expect(stage.resolution()).toBe(1.5)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 1080, height: 1920, resolution: 1.5 })

    clock.setQualityTier('low')
    expect(stage.resolution()).toBe(1)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 1080, height: 1920, resolution: 1 })

    clock.setQualityTier('high')
    expect(stage.resolution()).toBe(2)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 1080, height: 1920, resolution: 2 })

    stage.destroy()
    clock.setQualityTier('low')
    expect(mock.resizeCalls).toHaveLength(3)
    clock.dispose()
  })

  it('resolution=1 时切换 QualityTier 同样向 resize 传入逻辑尺寸', async () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false, initialTier: 'high' })
    const mock = createMockApp([], new Set(), { width: 720, height: 1280, resolution: 1 })

    const stage = createPixiStageManager({
      clock,
      app: mock.app,
      gsapDriver: {
        detachTicker: () => {},
        attachTicker: () => {},
        updateRoot: () => {},
      },
      devicePixelRatio: 1,
      maxResolution: 2,
      qualityResolutionMap: { high: 1, medium: 0.75, low: 0.5 },
      probeOptions: { hasWebGpu: true },
    })

    await stage.init()
    expect(stage.resolution()).toBe(1)

    clock.setQualityTier('medium')
    expect(stage.resolution()).toBe(0.75)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 720, height: 1280, resolution: 0.75 })

    clock.setQualityTier('low')
    expect(stage.resolution()).toBe(0.5)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 720, height: 1280, resolution: 0.5 })

    clock.setQualityTier('high')
    expect(stage.resolution()).toBe(1)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 720, height: 1280, resolution: 1 })

    stage.destroy()
    clock.dispose()
  })
})
