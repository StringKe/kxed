import { createPlatformAdapter, type VisibilityListener, type VisibilitySource } from '@kxed/solid'

export function createVisibilitySource(initialHidden = false) {
  let hidden = initialHidden
  const listeners = new Set<VisibilityListener>()
  const visibility: VisibilitySource = {
    isHidden: () => hidden,
    subscribe(fn) {
      listeners.add(fn)
      return () => listeners.delete(fn)
    },
  }
  return {
    visibility, listeners,
    setHidden(next: boolean) {
      hidden = next
      for (const fn of Array.from(listeners)) fn(next)
    },
  }
}

export function createMockVisibility(initialHidden = false) {
  const { visibility, setHidden } = createVisibilitySource(initialHidden)
  return { platform: createPlatformAdapter({ visibility }), setHidden }
}
