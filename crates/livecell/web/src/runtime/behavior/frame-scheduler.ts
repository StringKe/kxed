import { reportError } from '#runtime/protocol/errors'

function pageHidden() {
  return globalThis.document?.visibilityState === 'hidden'
}

// 隐藏标签页暂停 rAF：此时改用 microtask 提交，避免响应链在后台无界堆积。
export class KxedFrameScheduler {
  readonly #tasks = new Map<string, () => void>()
  #frame: number | null = null
  #microtask = false
  #watching = false

  #watchVisibility() {
    if (this.#watching || typeof document === 'undefined' || typeof document.addEventListener !== 'function') return
    this.#watching = true
    document.addEventListener('visibilitychange', () => {
      if (!pageHidden() || this.#frame === null) return
      cancelAnimationFrame(this.#frame)
      this.#flush()
    })
  }

  #flush() {
    this.#frame = null
    this.#microtask = false
    const tasks = [...this.#tasks.values()]
    this.#tasks.clear()
    for (const task of tasks) {
      try {
        task()
      } catch (error) {
        reportError(error)
      }
    }
  }

  schedule(key: string, task: () => void) {
    this.#tasks.set(key, task)
    if (this.#frame !== null || this.#microtask) return
    if (pageHidden()) {
      this.#microtask = true
      queueMicrotask(() => this.#flush())
      return
    }
    this.#watchVisibility()
    this.#frame = requestAnimationFrame(() => this.#flush())
  }

  cancel(key: string) {
    this.#tasks.delete(key)
    if (this.#tasks.size !== 0 || this.#frame === null) return
    cancelAnimationFrame(this.#frame)
    this.#frame = null
  }
}
