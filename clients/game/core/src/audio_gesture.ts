import {
  GestureDeduplicator,
  makeGestureConfigKey,
  normalizeGestureUnlockConfig,
  resolveGestureEvents,
} from './audio_gesture_dedupe.js'
import type { GestureUnlockEvent, GestureUnlockOptions, GestureUnlockTarget } from './audio_types.js'

interface ManagedGestureBinding {
  readonly target: GestureUnlockTarget
  readonly capture: boolean
  readonly listeners: ReadonlyArray<readonly [string, (event?: GestureUnlockEvent) => void]>
  readonly tokens: Set<symbol>
  attached: boolean
}

/** 按目标与配置去重托管手势解锁监听器：同目标同配置只挂一份监听，支持引用计数解绑与统一重挂/释放。 */
export class GestureUnlockRegistry {
  private readonly targetBindings = new Map<GestureUnlockTarget, Map<string, ManagedGestureBinding>>()
  private readonly deduplicator = new GestureDeduplicator()
  private readonly defaultOptions?: GestureUnlockOptions

  constructor(defaultOptions?: GestureUnlockOptions) {
    this.defaultOptions = defaultOptions
  }

  bind(
    target: GestureUnlockTarget,
    onGesture: () => void,
    attachNow: boolean,
    options?: GestureUnlockOptions,
  ): () => void {
    const config = normalizeGestureUnlockConfig(this.defaultOptions, options)
    const key = makeGestureConfigKey(config)
    let byKey = this.targetBindings.get(target)
    if (!byKey) {
      byKey = new Map()
      this.targetBindings.set(target, byKey)
    }

    let entry = byKey.get(key)
    if (!entry) {
      const events = resolveGestureEvents(config.pointerTriggers)
      const listeners = events.map((eventName) => [
        eventName,
        (event?: GestureUnlockEvent) => {
          if (this.deduplicator.evaluate(eventName, event, config) === 'trigger') {
            onGesture()
          }
        },
      ] as const)
      entry = {
        target,
        capture: config.capture,
        listeners,
        tokens: new Set(),
        attached: false,
      }
      byKey.set(key, entry)
    }

    const token = Symbol('gesture-unlock')
    entry.tokens.add(token)
    if (attachNow) {
      this.attachEntry(entry)
    }

    let unbound = false
    return () => {
      if (unbound) return
      unbound = true
      const currentMap = this.targetBindings.get(target)
      const current = currentMap?.get(key)
      if (!current || !currentMap) return
      current.tokens.delete(token)
      if (current.tokens.size === 0) {
        this.detachEntry(current)
        currentMap.delete(key)
        if (currentMap.size === 0) {
          this.targetBindings.delete(target)
        }
      }
    }
  }

  attachAll(): void {
    for (const byKey of this.targetBindings.values()) {
      for (const entry of byKey.values()) {
        this.attachEntry(entry)
      }
    }
  }

  detachAll(): void {
    for (const byKey of this.targetBindings.values()) {
      for (const entry of byKey.values()) {
        this.detachEntry(entry)
      }
    }
  }

  resetDeduplication(): void {
    this.deduplicator.reset()
  }

  clear(): void {
    this.detachAll()
    this.targetBindings.clear()
    this.deduplicator.reset()
  }

  private attachEntry(entry: ManagedGestureBinding): void {
    if (entry.attached) return
    entry.attached = true
    const opts = entry.capture ? { passive: true, capture: true } : { passive: true }
    for (const [eventName, listener] of entry.listeners) {
      entry.target.addEventListener(eventName, listener, opts)
    }
  }

  private detachEntry(entry: ManagedGestureBinding): void {
    if (!entry.attached) return
    entry.attached = false
    for (const [eventName, listener] of entry.listeners) {
      if (entry.capture) {
        entry.target.removeEventListener(eventName, listener, { capture: true })
      } else {
        entry.target.removeEventListener(eventName, listener)
      }
    }
  }
}
