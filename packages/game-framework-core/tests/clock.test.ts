import { describe, expect, it } from 'vitest'
import {
  createMasterClock,
  type FrameCallback,
  type FrameScheduler,
  type VisibilityListener,
  type VisibilitySource,
} from '../src/index.js'

class ManualScheduler implements FrameScheduler {
  private currentMs = 0
  private nextHandle = 1
  private pending = new Map<number, FrameCallback>()

  requestFrame(callback: FrameCallback): number {
    const handle = this.nextHandle++
    this.pending.set(handle, callback)
    return handle
  }

  cancelFrame(handle: number): void {
    this.pending.delete(handle)
  }

  now(): number {
    return this.currentMs
  }

  step(deltaMs: number): void {
    this.currentMs += deltaMs
    const entries = Array.from(this.pending.entries())
    this.pending.clear()
    for (const [, cb] of entries) {
      cb(this.currentMs)
    }
  }

  hasPending(): boolean {
    return this.pending.size > 0
  }
}

class ManualVisibility implements VisibilitySource {
  private hidden = false
  private listeners = new Set<VisibilityListener>()

  isHidden(): boolean {
    return this.hidden
  }

  subscribe(listener: VisibilityListener): () => void {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  setHidden(next: boolean): void {
    this.hidden = next
    for (const listener of this.listeners) {
      listener(next)
    }
  }
}

function simulateElapsed(fps: number, seconds: number): number {
  const scheduler = new ManualScheduler()
  const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
  let totalDt = 0
  clock.subscribe((dt) => {
    totalDt += dt
  })

  clock.start()
  scheduler.step(0)
  const frameCount = Math.round(fps * seconds)
  const stepMs = 1000 / fps
  for (let i = 0; i < frameCount; i += 1) {
    scheduler.step(stepMs)
  }
  clock.dispose()
  return totalDt
}

describe('MasterClock', () => {
  it('advances identical logical time at 60, 90, and 120 fps', () => {
    const elapsed60 = simulateElapsed(60, 2)
    const elapsed90 = simulateElapsed(90, 2)
    const elapsed120 = simulateElapsed(120, 2)

    expect(elapsed60).toBeCloseTo(2, 6)
    expect(elapsed90).toBeCloseTo(2, 6)
    expect(elapsed120).toBeCloseTo(2, 6)
  })

  it('clamps oversized frame delta to maxDt', () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({
      scheduler,
      maxDt: 0.05,
      autoPauseOnHidden: false,
    })
    const dts: number[] = []
    clock.subscribe((dt) => dts.push(dt))

    clock.start()
    scheduler.step(0)
    scheduler.step(2000)

    expect(dts).toEqual([0.05])
    expect(clock.elapsed()).toBeCloseTo(0.05, 6)
    clock.dispose()
  })

  it('degrades qualityTier on sustained low FPS and recovers with hysteresis', () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({
      scheduler,
      sampleWindow: 5,
      lowFpsThreshold: 30,
      mediumFpsThreshold: 50,
      hysteresisFps: 5,
      autoPauseOnHidden: false,
    })

    clock.start()
    scheduler.step(0)
    expect(clock.qualityTier()).toBe('high')

    for (let i = 0; i < 5; i += 1) {
      scheduler.step(25)
    }
    expect(clock.fps()).toBeCloseTo(40, 1)
    expect(clock.qualityTier()).toBe('medium')

    for (let i = 0; i < 5; i += 1) {
      scheduler.step(50)
    }
    expect(clock.fps()).toBeCloseTo(20, 1)
    expect(clock.qualityTier()).toBe('low')

    for (let i = 0; i < 5; i += 1) {
      scheduler.step(1000 / 60)
    }
    expect(clock.fps()).toBeCloseTo(60, 1)
    expect(clock.qualityTier()).toBe('high')
    clock.dispose()
  })

  it('pauses on hidden visibility and resumes without frame jump', () => {
    const scheduler = new ManualScheduler()
    const visibility = new ManualVisibility()
    const clock = createMasterClock({ scheduler, visibility })
    const dts: number[] = []
    clock.subscribe((dt) => dts.push(dt))

    clock.start()
    scheduler.step(0)
    scheduler.step(16)
    expect(dts.length).toBe(1)

    visibility.setHidden(true)
    expect(clock.paused()).toBe(true)
    expect(scheduler.hasPending()).toBe(false)

    scheduler.step(5000)
    visibility.setHidden(false)
    expect(clock.paused()).toBe(false)

    scheduler.step(0)
    scheduler.step(16)
    expect(dts.length).toBe(2)
    expect(dts[1]).toBeCloseTo(0.016, 6)
    clock.dispose()
  })
})
