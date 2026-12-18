import { spawn, type ChildProcess } from 'node:child_process'
import fs from 'node:fs/promises'
import path from 'node:path'
import readline from 'node:readline'
import type { ViteDevServer } from 'vite'
import { checkBinaryCapabilities, runCargoBuild } from './build.ts'
import { syncContract } from './contract.ts'
import { KXED_PLUGIN_REV, type ResolvedOptions } from './options.ts'
import type { OverlayReporter } from './overlay.ts'
import { toHttpUrl, waitForBackendReady } from './ready.ts'
import { buildBackendEnv } from './safety.ts'
import { createWatchFilter, mergeTaskKind, SerialLatestQueue, type TaskKind, type WatchFilterParams } from './watch.ts'

export { createWatchFilter, mergeTaskKind, SerialLatestQueue, type TaskKind, type WatchFilterParams }

export type SupervisorState = 'idle' | 'starting' | 'ready' | 'restarting' | 'stopped' | 'error'

const PORT_RETRY_STEP_MS = 50
const PORT_RETRY_LIMIT_MS = 5_000

export interface SupervisorDeps {
  options: ResolvedOptions
  port: number
  overlay: OverlayReporter
  getServer: () => ViteDevServer | null
  log: (msg: string) => void
  warn: (msg: string) => void
  error: (msg: string) => void
}

export class BackendSupervisor {
  private readonly deps: SupervisorDeps
  private readonly queue: SerialLatestQueue
  private state: SupervisorState = 'idle'
  private child: ChildProcess | null = null
  private currentBin: string | null = null
  private readyWaiters: ((ready: boolean) => void)[] = []
  private checkedCapabilities = false
  private hasRpcTs = true

  constructor(deps: SupervisorDeps) {
    this.deps = deps
    this.currentBin = deps.options.backend.bin ?? null
    this.queue = new SerialLatestQueue((kind, signal) => this.executeTask(kind, signal), 300)
  }

  getState(): SupervisorState {
    return this.state
  }

  isReady(): boolean {
    return this.state === 'ready'
  }

  waitForReady(timeoutMs: number): Promise<boolean> {
    if (this.state === 'ready') return Promise.resolve(true)
    if (this.state === 'stopped') return Promise.resolve(false)
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.readyWaiters = this.readyWaiters.filter((fn) => fn !== onReady)
        resolve(false)
      }, timeoutMs)
      const onReady = (ready: boolean) => {
        clearTimeout(timer)
        resolve(ready)
      }
      this.readyWaiters.push(onReady)
    })
  }

  start(): void {
    this.state = 'starting'
    const kind: TaskKind = this.deps.options.backend.bin ? 'restart-only' : 'build-and-restart'
    this.queue.enqueue(kind)
  }

  onFileChange(kind: TaskKind): void {
    this.queue.schedule(kind)
  }

  async triggerContractSync(): Promise<void> {
    if (!this.currentBin) return
    await this.syncTypes(this.currentBin)
  }

  async stop(): Promise<void> {
    this.queue.close()
    this.state = 'stopped'
    this.flushWaiters(false)
    await this.stopChild()
  }

  killSync(): void {
    const pid = this.child?.pid
    if (!pid) return
    try {
      process.kill(-pid, 'SIGKILL')
    } catch {
      try {
        this.child?.kill('SIGKILL')
      } catch {
        // 进程已退出时忽略 ESRCH。
      }
    }
    this.child = null
  }

  private flushWaiters(ready: boolean): void {
    const waiters = this.readyWaiters
    this.readyWaiters = []
    for (const fn of waiters) fn(ready)
  }

  private async executeTask(kind: TaskKind, signal: AbortSignal): Promise<void> {
    const { options, overlay, getServer } = this.deps
    const env = buildBackendEnv({
      baseEnv: process.env,
      backendEnv: options.backend.env,
      port: this.deps.port,
      addrFile: options.backend.addrFile,
    })

    let binPath = this.currentBin
    if (kind === 'build-and-restart' || !binPath) {
      try {
        const built = await runCargoBuild({
          cwd: options.backend.cwd,
          command: options.backend.build,
          pkg: options.backend.package,
          env,
          signal,
          onOutput: (text) => this.deps.log(text.trimEnd()),
        })
        binPath = built.executable
        this.currentBin = binPath
        this.checkedCapabilities = false
        this.hasRpcTs = true
      } catch (err) {
        if (signal.aborted) return
        const msg = err instanceof Error ? err.message : String(err)
        this.deps.error(msg)
        overlay.sendError(getServer(), msg)
        return
      }
    }

    if (!this.checkedCapabilities) {
      this.checkedCapabilities = true
      const check = await checkBinaryCapabilities(binPath, KXED_PLUGIN_REV, env)
      for (const w of check.warnings) this.deps.warn(w)
      if (check.errors.length > 0) {
        this.hasRpcTs = false
        const msg = check.errors.join('\n')
        this.deps.error(msg)
        overlay.sendError(getServer(), msg)
      }
    }

    // 必须在向旧进程发 SIGTERM 之前切为 restarting，确保排空期间的新请求进入排队。
    const hadOld = this.child !== null
    this.state = hadOld ? 'restarting' : 'starting'
    await this.stopChild()

    if (options.types.source === 'cli') {
      await this.syncTypes(binPath)
    }

    try {
      const pid = await this.spawnAndWaitReady(binPath, env, signal)
      this.state = 'ready'
      this.flushWaiters(true)
      overlay.sendReady(getServer())
      if (hadOld) overlay.sendBackendRestart(getServer(), pid)
      if (options.types.source === 'http') {
        await this.syncTypes(binPath)
      }
    } catch (err) {
      if (signal.aborted) return
      this.state = 'error'
      this.flushWaiters(false)
      const msg = err instanceof Error ? err.message : String(err)
      this.deps.error(msg)
      overlay.sendError(getServer(), msg)
    }
  }

  private async syncTypes(binPath: string): Promise<void> {
    if (!this.hasRpcTs) return
    const { options, overlay, getServer } = this.deps
    try {
      const summary = await syncContract({
        binPath,
        outPath: options.types.out,
        source: options.types.source,
        target: options.types.target,
        localDescribe: options.types.localDescribe,
        desktop: options.types.desktop,
        targetUrl: toHttpUrl(`127.0.0.1:${this.deps.port}`),
        tokenEnv: options.types.token?.env,
        env: buildBackendEnv({
          baseEnv: process.env,
          backendEnv: options.backend.env,
          port: this.deps.port,
          addrFile: options.backend.addrFile,
        }),
      })
      if (summary.changed) {
        const parts: string[] = []
        if (summary.added.length > 0) parts.push(`新增: ${summary.added.join(', ')}`)
        if (summary.removed.length > 0) parts.push(`移除: ${summary.removed.join(', ')}`)
        this.deps.log(`[kxed] 合同已更新 (${options.types.out})${parts.length > 0 ? ` [${parts.join(' | ')}]` : ''}`)
        overlay.sendContractChanged(getServer(), summary)
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      this.deps.warn(`${msg}（保留旧生成物，合同可能已过期）`)
      overlay.sendError(getServer(), `${msg}\n合同可能已过期`)
    }
  }

  private async spawnAndWaitReady(binPath: string, env: Record<string, string>, signal: AbortSignal): Promise<number> {
    const { options } = this.deps
    const retryDeadline = Date.now() + PORT_RETRY_LIMIT_MS
    let lastError: Error | null = null

    while (Date.now() <= retryDeadline) {
      await fs.mkdir(path.dirname(options.backend.addrFile), { recursive: true })
      await fs.unlink(options.backend.addrFile).catch(() => undefined)
      // stop() 可能在上面的 await 期间已经清理过子进程，此时不能再起新进程。
      if (signal.aborted) throw new Error('[kxed] 后端启动已取消')

      const child = spawn(binPath, options.backend.args, {
        cwd: options.backend.cwd,
        env,
        detached: true,
        stdio: ['ignore', 'pipe', 'pipe'],
      })
      this.child = child
      let exited = false
      let exitCode: number | null = null
      child.once('exit', (code) => {
        exited = true
        exitCode = code
        if (this.child === child) this.child = null
      })

      // 没有 error 监听器时，二进制不可执行会抛未捕获异常拖垮 Vite 进程。
      let spawnError: Error | null = null
      child.once('error', (err) => {
        spawnError = err
      })

      this.pipeOutput(child)
      const pid = child.pid
      if (!pid) {
        this.child = null
        const reason = (spawnError as Error | null)?.message
        throw new Error(`[kxed] 无法启动后端进程 "${binPath}"${reason ? `: ${reason}` : ''}`)
      }

      try {
        await waitForBackendReady({
          addrFile: options.backend.addrFile,
          expectedPid: pid,
          timeoutMs: options.backend.readyTimeout,
          isAlive: () => !exited,
          signal,
        })
        return pid
      } catch (err) {
        lastError = err instanceof Error ? err : new Error(String(err))
        // 被取消的启动不能留下仍占用端口的后端进程。
        if (signal.aborted) await this.stopChild()
        if (!exited || signal.aborted || exitCode === 0) throw lastError
        await new Promise((resolve) => setTimeout(resolve, PORT_RETRY_STEP_MS))
      }
    }

    throw lastError ?? new Error('[kxed] 后端启动重试超时')
  }

  private pipeOutput(child: ChildProcess): void {
    if (child.stdout) {
      const rl = readline.createInterface({ input: child.stdout })
      rl.on('line', (line) => this.deps.log(`[kxed] ${line}`))
    }
    if (child.stderr) {
      const rl = readline.createInterface({ input: child.stderr })
      rl.on('line', (line) => this.deps.log(`[kxed] ${line}`))
    }
  }

  private async stopChild(): Promise<void> {
    const child = this.child
    if (!child || child.exitCode !== null || !child.pid) {
      this.child = null
      return
    }
    const pid = child.pid
    const timeoutMs = this.deps.options.backend.shutdownTimeout

    await new Promise<void>((resolve) => {
      let settled = false
      const finish = () => {
        if (settled) return
        settled = true
        clearTimeout(timer)
        if (this.child === child) this.child = null
        resolve()
      }
      child.once('exit', finish)
      const timer = setTimeout(() => {
        try {
          process.kill(-pid, 'SIGKILL')
        } catch {
          child.kill('SIGKILL')
        }
        finish()
      }, timeoutMs)

      try {
        process.kill(-pid, 'SIGTERM')
      } catch {
        finish()
      }
    })
  }
}
