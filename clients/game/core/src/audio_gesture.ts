import { GESTURE_EVENTS, type GestureUnlockTarget } from './audio_types.js'

interface ManagedGestureTarget {
  readonly listener: () => void
  readonly tokens: Set<symbol>
  attached: boolean
}

/** 按目标去重托管手势解锁监听器：同一目标只挂一份监听，支持按句柄计数解绑与统一重挂/释放。 */
export class GestureUnlockRegistry {
  private readonly targets = new Map<GestureUnlockTarget, ManagedGestureTarget>()

  bind(
    target: GestureUnlockTarget,
    onGesture: () => void,
    attachNow: boolean,
  ): () => void {
    let entry = this.targets.get(target)
    if (!entry) {
      entry = {
        listener: onGesture,
        tokens: new Set(),
        attached: false,
      }
      this.targets.set(target, entry)
    }

    const token = Symbol('gesture-unlock')
    entry.tokens.add(token)
    if (attachNow) {
      this.attachTarget(target, entry)
    }

    let unbound = false
    return () => {
      if (unbound) return
      unbound = true
      const current = this.targets.get(target)
      if (!current) return
      current.tokens.delete(token)
      if (current.tokens.size === 0) {
        this.detachTarget(target, current)
        this.targets.delete(target)
      }
    }
  }

  attachAll(): void {
    for (const [target, entry] of this.targets) {
      this.attachTarget(target, entry)
    }
  }

  detachAll(): void {
    for (const [target, entry] of this.targets) {
      this.detachTarget(target, entry)
    }
  }

  clear(): void {
    this.detachAll()
    this.targets.clear()
  }

  private attachTarget(target: GestureUnlockTarget, entry: ManagedGestureTarget): void {
    if (entry.attached) return
    entry.attached = true
    for (const eventName of GESTURE_EVENTS) {
      target.addEventListener(eventName, entry.listener, { passive: true })
    }
  }

  private detachTarget(target: GestureUnlockTarget, entry: ManagedGestureTarget): void {
    if (!entry.attached) return
    entry.attached = false
    for (const eventName of GESTURE_EVENTS) {
      target.removeEventListener(eventName, entry.listener)
    }
  }
}
