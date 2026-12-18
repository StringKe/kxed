import type {
  AudioBackendAdapter, GestureListenerOptions, GestureUnlockEvent, GestureUnlockTarget,
} from '../src/index.js'

export const GESTURE_EVENT_COUNT = 5

export function permutations<T>(items: readonly T[]): T[][] {
  if (!items.length) return [[]]
  return items.flatMap((item, index) =>
    permutations(items.filter((_, i) => i !== index)).map(rest => [item, ...rest]),
  )
}

export interface Deferred<T> {
  promise: Promise<T>
  resolve: (value: T) => void
  reject: (reason?: unknown) => void
}

export function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

export async function flushMicrotasks(rounds = 6): Promise<void> {
  for (let i = 0; i < rounds; i += 1) {
    await Promise.resolve()
  }
}

interface GestureTarget extends GestureUnlockTarget {
  addCalls: number
  removeCalls: number
  lastAddOptions?: GestureListenerOptions
  lastRemoveOptions?: boolean | { capture?: boolean }
  activeCount(): number
  hasType(type: string): boolean
  listenerCount(type: string): number
  dispatch(type: string, event?: GestureUnlockEvent): void
}

export function createGestureTarget(): GestureTarget {
  const listeners = new Map<string, Set<(event?: GestureUnlockEvent) => void>>()
  let addCalls = 0
  let removeCalls = 0
  let lastAddOptions: GestureListenerOptions | undefined
  let lastRemoveOptions: boolean | { capture?: boolean } | undefined

  return {
    get addCalls() {
      return addCalls
    },
    get removeCalls() {
      return removeCalls
    },
    get lastAddOptions() {
      return lastAddOptions
    },
    get lastRemoveOptions() {
      return lastRemoveOptions
    },
    addEventListener(type, fn, opts) {
      addCalls += 1
      lastAddOptions = opts
      let set = listeners.get(type)
      if (!set) {
        set = new Set()
        listeners.set(type, set)
      }
      set.add(fn)
    },
    removeEventListener(type, fn, opts) {
      removeCalls += 1
      lastRemoveOptions = opts
      listeners.get(type)?.delete(fn)
    },
    activeCount() {
      let total = 0
      for (const set of listeners.values()) total += set.size
      return total
    },
    listenerCount(type) {
      return listeners.get(type)?.size ?? 0
    },
    hasType(type) {
      return (listeners.get(type)?.size ?? 0) > 0
    },
    dispatch(type, event) {
      for (const fn of Array.from(listeners.get(type) ?? [])) {
        fn(event)
      }
    },
  }
}

export function createPendingBackend() {
  const pending: Array<Deferred<boolean>> = []
  let running = false
  const backend: AudioBackendAdapter = {
    setMasterGain() {},
    setTrackGain() {},
    play() {},
    isUnlocked: () => running,
    unlock() {
      const d = createDeferred<boolean>()
      pending.push(d)
      return d.promise
    },
  }
  return {
    backend,
    pending,
    get attempts() {
      return pending.length
    },
    setRunning(next: boolean) {
      running = next
    },
  }
}
