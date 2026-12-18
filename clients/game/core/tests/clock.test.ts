import { describe, expect, it } from 'vitest'
import { createMasterClock } from '../src/index.js'
import { ManualScheduler } from '../../tests/frame_scheduler.js'
import { createMockVisibility } from './visibility.js'

describe('MasterClock', () => {
  it('按秒数 dt 保持 60fps 与 120fps 一致推进并限制 maxDt', () => {
    const scheduler60 = new ManualScheduler()
    const clock60 = createMasterClock({ scheduler: scheduler60, autoPauseOnHidden: false })
    let elapsed60 = 0
    clock60.subscribe((dt) => {
      elapsed60 += dt
    })
    clock60.start()
    scheduler60.step(0)
    for (let i = 0; i < 6; i += 1) scheduler60.step(16.6667)

    const scheduler120 = new ManualScheduler()
    const clock120 = createMasterClock({ scheduler: scheduler120, autoPauseOnHidden: false })
    let elapsed120 = 0
    clock120.subscribe((dt) => {
      elapsed120 += dt
    })
    clock120.start()
    scheduler120.step(0)
    for (let i = 0; i < 12; i += 1) scheduler120.step(8.3333)

    expect(Math.abs(elapsed60 - elapsed120)).toBeLessThan(0.001)

    // 切后台超长 dt 钳位到 maxDt (0.1s)
    scheduler60.step(5000)
    expect(clock60.elapsed()).toBeCloseTo(0.2, 3)

    clock60.dispose()
    clock120.dispose()
  })

  it('根据 FPS 采样动态降级并在滞回区间后恢复画质', () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({
      scheduler,
      autoPauseOnHidden: false,
      sampleWindow: 4,
      lowFpsThreshold: 30,
      mediumFpsThreshold: 50,
      hysteresisFps: 5,
    })

    clock.start()
    scheduler.step(0)
    // ~40 fps -> medium
    for (let i = 0; i < 4; i += 1) scheduler.step(25)
    expect(clock.qualityTier()).toBe('medium')

    // ~20 fps -> low
    for (let i = 0; i < 4; i += 1) scheduler.step(50)
    expect(clock.qualityTier()).toBe('low')

    // 32 fps (< 30 + 5 滞回) 保持 low
    for (let i = 0; i < 4; i += 1) scheduler.step(31.25)
    expect(clock.qualityTier()).toBe('low')

    // 60 fps (>= 50 + 5) 恢复 high
    for (let i = 0; i < 4; i += 1) scheduler.step(16.6667)
    expect(clock.qualityTier()).toBe('high')

    clock.dispose()
  })

  it('监听器抛错后仍排下一帧，时钟继续推进', () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    let calls = 0
    clock.subscribe(() => {
      calls += 1
      if (calls === 1) throw new Error('render failed')
    })
    clock.start()
    scheduler.step(0)
    expect(() => scheduler.step(16)).toThrow('render failed')
    scheduler.step(16)
    expect(calls).toBe(2)
    clock.dispose()
  })

  it('一次长卡顿不会把画质档位直接降到 low', () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({
      scheduler,
      autoPauseOnHidden: false,
      sampleWindow: 4,
      lowFpsThreshold: 20,
      mediumFpsThreshold: 50,
    })
    clock.start()
    scheduler.step(0)
    for (let i = 0; i < 3; i += 1) scheduler.step(16.6667)
    scheduler.step(2000)
    expect(clock.qualityTier()).toBe('medium')
    clock.dispose()
  })

  it('订阅 @kxed/solid PlatformAdapter 实现切后台自动挂起及低内存降级', () => {
    const scheduler = new ManualScheduler()
    const { platform, setHidden } = createMockVisibility()
    const clock = createMasterClock({ scheduler, platform })
    clock.start()
    expect(clock.paused()).toBe(false)
    setHidden(true)
    expect(clock.paused()).toBe(true)
    setHidden(false)
    expect(clock.paused()).toBe(false)

    platform.emitLowMemory('native')
    expect(clock.qualityTier()).toBe('low')
    clock.dispose()
    platform.dispose()
  })

  it('后台启动或重新启动时不计入隐藏帧，回到前台只累计新帧间隔', () => {
    for (const dt of [16, 1000 / 60, 1000 / 90, 1000 / 120]) {
      const scheduler = new ManualScheduler()
      const { platform, setHidden } = createMockVisibility(true)
      const clock = createMasterClock({ scheduler, platform })
      let elapsed = 0
      for (let frames = 1; frames <= 6; frames++) {
        clock.start()
        expect(clock.running()).toBe(true)
        expect(clock.paused()).toBe(true)
        for (let i = 0; i < frames; i++) scheduler.step(dt)
        expect(clock.elapsed()).toBeCloseTo(elapsed, 6)

        setHidden(false)
        expect(clock.paused()).toBe(false)
        scheduler.step(0)
        for (let i = 0; i < frames; i++) scheduler.step(dt)
        elapsed += frames * dt / 1000
        expect(clock.elapsed()).toBeCloseTo(elapsed, 6)
        clock.stop()
        setHidden(true)
      }
      clock.dispose()
      platform.dispose()
    }
  })
})
