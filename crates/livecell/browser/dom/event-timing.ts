type Pending = { element: Element; key: string; timer: number }

export class EventTiming {
  private readonly pending = new Set<Pending>()
  private timers = new WeakMap<Element, Map<string, Pending>>()
  private last = new WeakMap<Element, Map<string, number>>()

  run(element: Element, key: string, debounce: number, throttle: number | undefined, callback: () => void) {
    this.cancel(element, key)
    const previous = this.last.get(element)?.get(key)
    const delay = throttle === undefined ? debounce : previous === undefined ? 0 : Math.max(0, throttle - (performance.now() - previous))
    const invoke = () => {
      const last = this.last.get(element) || new Map<string, number>()
      last.set(key, performance.now())
      this.last.set(element, last)
      callback()
    }
    if (delay === 0) return invoke()
    const pending = {
      element,
      key,
      timer: window.setTimeout(() => {
        this.pending.delete(pending)
        this.timers.get(element)?.delete(key)
        invoke()
      }, delay),
    }
    const timers = this.timers.get(element) || new Map<string, Pending>()
    timers.set(key, pending)
    this.timers.set(element, timers)
    this.pending.add(pending)
  }

  cancel(element: Element, key: string) {
    const timers = this.timers.get(element)
    const pending = timers?.get(key)
    if (!pending) return
    window.clearTimeout(pending.timer)
    this.pending.delete(pending)
    timers?.delete(key)
  }

  clear() {
    for (const pending of this.pending) window.clearTimeout(pending.timer)
    this.pending.clear()
    this.timers = new WeakMap()
    this.last = new WeakMap()
  }
}

export function eventDelay(value: unknown, fallback = 0): number {
  if (value === undefined || value === null || value === '') return fallback
  const parsed = Number(value)
  return Number.isFinite(parsed) && parsed >= 0 ? Math.min(parsed, 2_147_483_647) : fallback
}
