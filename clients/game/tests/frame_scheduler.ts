import type { FrameCallback, FrameScheduler } from '../core/src/index.js'

export class ManualScheduler implements FrameScheduler {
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
    const pending = Array.from(this.callbacks.values())
    this.callbacks.clear()
    for (const cb of pending) {
      cb(this.nowMs)
    }
  }
}
