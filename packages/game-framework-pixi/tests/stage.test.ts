import { Container, type ApplicationOptions } from 'pixi.js'
import { describe, expect, it } from 'vitest'
import {
  createMasterClock,
  type FrameCallback,
  type FrameScheduler,
} from '@stringke/game-framework-core'
import {
  createPixiStageManager,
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

function createMockApp(events: string[]): MockAppContext {
  const stage = new Container()
  const initCalls: Array<Partial<ApplicationOptions> | undefined> = []
  const resizeCalls: Array<{ width: number; height: number; resolution?: number }> = []
  let renders = 0
  let isDestroyed = false

  const renderer = {
    resolution: 2,
    width: 2160,
    height: 3840,
    resize(width: number, height: number, resolution?: number) {
      resizeCalls.push({ width, height, resolution })
      if (resolution !== undefined) {
        renderer.resolution = resolution
      }
      renderer.width = width * renderer.resolution
      renderer.height = height * renderer.resolution
    },
  }

  const app: PixiApplicationLike = {
    stage,
    renderer,
    async init(options) {
      initCalls.push(options)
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

  it('响应 MasterClock 的 QualityTier 动态降级并缩放 renderer 分辨率', async () => {
    const events: string[] = []
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false, initialTier: 'high' })
    const mock = createMockApp(events)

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
    })

    await stage.init()
    expect(stage.resolution()).toBe(2)

    clock.setQualityTier('medium')
    expect(stage.resolution()).toBe(1.5)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 1080, height: 1920, resolution: 1.5 })

    clock.setQualityTier('low')
    expect(stage.resolution()).toBe(1)
    expect(mock.resizeCalls.at(-1)).toEqual({ width: 1080, height: 1920, resolution: 1 })

    stage.destroy()
    clock.setQualityTier('high')
    expect(mock.resizeCalls).toHaveLength(2)
    clock.dispose()
  })
})
