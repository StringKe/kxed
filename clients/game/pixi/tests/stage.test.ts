import { describe, expect, it } from 'vitest'
import { createMasterClock, type QualityTier } from '@kxed/game-core'
import { ManualScheduler } from '../../tests/frame_scheduler.js'
import {
  createPixiStageManager,
  probeRendererPreference,
  type GsapClockDriver,
  type SpineUpdatable,
} from '../src/index.js'
import { createStageAppFixture, noopGsapDriver } from './stage_fixture.js'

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
    const mock = createStageAppFixture({ events, size: { width: 1080, height: 1920, resolution: 2 } })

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
    expect(mock.stage.destroyed).toBe(true)
    clock.dispose()
  })

  it('按可用性依次尝试 WebGPU、WebGL 和 Canvas，全部失败时报告最后一个错误', async () => {
    const clock = createMasterClock({ scheduler: new ManualScheduler(), autoPauseOnHidden: false })
    const backends = ['webgpu', 'webgl', 'canvas'] as const
    for (const hasWebGpu of [true, false]) {
      const candidates = hasWebGpu ? backends : backends.slice(1)
      for (let mask = 0; mask < 1 << candidates.length; mask++) {
        const failed = new Set(candidates.filter((_, i) => mask & (1 << i)))
        const expected = candidates.find((name) => !failed.has(name))
        const mock = createStageAppFixture({ failBackends: failed })
        const stage = createPixiStageManager({
          clock,
          app: mock.app,
          gsapDriver: noopGsapDriver,
          probeOptions: { userAgent: 'Mozilla/5.0 (Macintosh)', hasWebGpu },
        })
        const failure = await stage.init().catch((error: Error) => error.message)
        const attempts = expected ? candidates.slice(0, candidates.indexOf(expected) + 1) : candidates
        expect(mock.initCalls.map((c) => c?.preference)).toEqual(attempts)
        expect(stage.initialized()).toBe(Boolean(expected))
        if (expected) {
          expect(failure).toBeUndefined()
          expect(stage.rendererBackend()).toBe(expected)
          expect(stage.degraded()).toBe(expected !== candidates[0])
        } else {
          expect(failure).toBe('canvas adapter unavailable')
        }
        stage.destroy()
        expect(mock.stage.destroyed).toBe(Boolean(expected))
      }
    }
    clock.dispose()
  })

  it('异步初始化期间销毁舞台只回收一次上下文且不触碰 GSAP', async () => {
    const clock = createMasterClock({ scheduler: new ManualScheduler(), autoPauseOnHidden: false })
    for (const destroys of [1, 2, 5]) {
      let releaseInit!: () => void
      const events: string[] = []
      const mock = createStageAppFixture({ events, size: { width: 1080, height: 1920, resolution: 2 } })
      mock.app.init = () => new Promise<void>((resolve) => { releaseInit = resolve })
      const stage = createPixiStageManager({
        clock,
        app: mock.app,
        gsapDriver: {
          detachTicker: () => events.push('detach'),
          attachTicker: () => events.push('attach'),
          updateRoot() {},
        },
      })
      const pending = stage.init()
      for (let i = 0; i < destroys; i++) stage.destroy()
      releaseInit()
      await pending
      expect(mock.stage.destroyed).toBe(true)
      expect(events).toEqual(['app.destroy'])
    }
    clock.dispose()
  })

  it('任意画质切换只改变分辨率，逻辑宽高不漂移，销毁后停止 resize', async () => {
    const tiers = ['medium', 'low', 'high'] as const
    const defaults = { high: 2, medium: 1.5, low: 1 }
    const custom = { high: 1, medium: 0.75, low: 0.5 }
    for (const [width, height, devicePixelRatio, qualityResolutionMap] of [
      [1080, 1920, 3, undefined], [720, 1280, 1, custom],
      [390, 844, 1.25, undefined], [1366, 768, 1.75, undefined], [375, 812, 1, undefined],
    ] as const) {
      const clock = createMasterClock({ scheduler: new ManualScheduler(), autoPauseOnHidden: false, initialTier: 'high' })
      const expected = (tier: QualityTier) => Math.min(devicePixelRatio, (qualityResolutionMap ?? defaults)[tier])
      let resolution = expected('high')
      const mock = createStageAppFixture({ size: { width, height, resolution } })
      const stage = createPixiStageManager({
        clock, app: mock.app, gsapDriver: noopGsapDriver,
        devicePixelRatio, maxResolution: 2, qualityResolutionMap, probeOptions: { hasWebGpu: true },
      })
      await stage.init()
      expect(stage.resolution()).toBe(resolution)
      let changes = 0
      const sequence = [...tiers, ...tiers.flatMap(from => tiers.flatMap(to => [from, to])), ...tiers]
      for (const tier of sequence) {
        clock.setQualityTier(tier)
        const next = expected(tier)
        if (next !== resolution) {
          changes++
          expect(mock.resizeCalls.at(-1)).toEqual({ width, height, resolution: next })
        }
        expect(mock.resizeCalls).toHaveLength(changes)
        expect(stage.resolution()).toBe(next)
        resolution = next
      }
      stage.destroy()
      clock.setQualityTier('low')
      expect(mock.resizeCalls).toHaveLength(changes)
      clock.dispose()
    }
  })
})
