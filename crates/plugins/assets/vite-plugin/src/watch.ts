import path from 'node:path'

export type TaskKind = 'build-and-restart' | 'restart-only'

const IGNORED_SEGMENTS = new Set(['target', 'node_modules', '.git'])

export function mergeTaskKind(a: TaskKind | null, b: TaskKind): TaskKind {
  if (a === 'build-and-restart' || b === 'build-and-restart') return 'build-and-restart'
  return 'restart-only'
}

export class SerialLatestQueue {
  private readonly debounceMs: number
  private readonly runner: (kind: TaskKind, signal: AbortSignal) => Promise<void>
  private debounceTimer: ReturnType<typeof setTimeout> | null = null
  private debouncedKind: TaskKind | null = null
  private pending: TaskKind | null = null
  private running = false
  private currentAbort: AbortController | null = null
  private closed = false

  constructor(runner: (kind: TaskKind, signal: AbortSignal) => Promise<void>, debounceMs = 300) {
    this.runner = runner
    this.debounceMs = debounceMs
  }

  schedule(kind: TaskKind): void {
    if (this.closed) return
    this.debouncedKind = mergeTaskKind(this.debouncedKind, kind)
    if (this.debounceTimer) clearTimeout(this.debounceTimer)
    if (this.debounceMs <= 0) {
      const next = this.debouncedKind
      this.debouncedKind = null
      this.enqueue(next)
      return
    }
    this.debounceTimer = setTimeout(() => {
      this.debounceTimer = null
      const next = this.debouncedKind
      this.debouncedKind = null
      if (next) this.enqueue(next)
    }, this.debounceMs)
  }

  enqueue(kind: TaskKind): void {
    if (this.closed) return
    if (this.running) {
      this.pending = mergeTaskKind(this.pending, kind)
      this.currentAbort?.abort()
      return
    }
    void this.drain(kind)
  }

  close(): void {
    this.closed = true
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer)
      this.debounceTimer = null
    }
    this.debouncedKind = null
    this.pending = null
    this.currentAbort?.abort()
  }

  private async drain(initial: TaskKind): Promise<void> {
    this.running = true
    let next: TaskKind | null = initial
    while (next && !this.closed) {
      const controller = new AbortController()
      this.currentAbort = controller
      try {
        await this.runner(next, controller.signal)
      } catch {
        // 单个任务失败由 runner 内部通过日志与 overlay 上报，队列继续处理后续事件。
      }
      this.currentAbort = null
      next = this.pending
      this.pending = null
    }
    this.running = false
  }
}

export interface WatchFilterParams {
  cwd: string
  watch: readonly string[]
  watchConfig: readonly string[]
  outPath: string
  extraWatchDirs?: readonly string[]
}

export function createWatchFilter(params: WatchFilterParams): (filePath: string) => TaskKind | null {
  const outAbs = path.resolve(params.outPath)
  const watchEntries = [...params.watch, ...(params.extraWatchDirs ?? [])].map((item) => path.resolve(params.cwd, item))
  const configEntries = params.watchConfig.map((item) => path.resolve(params.cwd, item))

  return (rawPath: string): TaskKind | null => {
    const abs = path.resolve(rawPath)
    if (abs === outAbs || abs.startsWith(`${outAbs}.tmp-`)) return null
    // 只看相对项目根的路径，项目自身位于名为 target 的目录下时不能全部忽略。
    const segments = path.relative(params.cwd, abs).split(path.sep)
    if (segments.some((seg) => IGNORED_SEGMENTS.has(seg))) return null

    const base = path.basename(abs)
    if (matchesAnyEntry(abs, watchEntries)) {
      if (base.endsWith('.rs') || base === 'Cargo.toml' || base === 'Cargo.lock' || base === 'build.rs') {
        return 'build-and-restart'
      }
    }

    if (matchesAnyEntry(abs, configEntries) || base === '.env' || base.startsWith('.env.')) {
      return 'restart-only'
    }

    return null
  }
}

function matchesAnyEntry(abs: string, entries: readonly string[]): boolean {
  for (const entry of entries) {
    if (abs === entry || abs.startsWith(`${entry}${path.sep}`)) return true
  }
  return false
}
