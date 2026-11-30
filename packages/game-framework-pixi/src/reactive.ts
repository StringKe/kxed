import { createRoot } from 'solid-js'

export interface DestroyableContainer {
  readonly destroyed?: boolean
  on(event: 'destroyed', fn: (...args: unknown[]) => void): unknown
  off(event: 'destroyed', fn: (...args: unknown[]) => void): unknown
}

export interface SceneRootHandle<T> {
  readonly value: T
  readonly isDisposed: () => boolean
  dispose(): void
}

/** 将 SolidJS 响应式根作用域绑定到 Pixi 容器生命周期，容器销毁时自动清理全部 Effect。 */
export function createSceneRoot<T>(
  container: DestroyableContainer,
  fn: (dispose: () => void) => T,
): SceneRootHandle<T> {
  let disposed = false
  let disposeRoot = () => {}

  const cleanup = () => {
    if (disposed) return
    disposed = true
    container.off('destroyed', cleanup)
    disposeRoot()
  }

  const value = createRoot((dispose) => {
    disposeRoot = dispose
    return fn(cleanup)
  })

  if (container.destroyed) {
    cleanup()
  } else {
    container.on('destroyed', cleanup)
  }

  return {
    value,
    isDisposed: () => disposed,
    dispose: cleanup,
  }
}
