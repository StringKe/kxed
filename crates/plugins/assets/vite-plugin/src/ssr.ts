import { spawn, type ChildProcess } from 'node:child_process'
import crypto from 'node:crypto'
import fs from 'node:fs'
import fsp from 'node:fs/promises'
import path from 'node:path'
import readline from 'node:readline'
import type { ViteDevServer } from 'vite'
import { runCommandCapture } from './build.ts'
import { atomicWriteIfChanged } from './contract.ts'
import type { KxedSsrCheckMode, ResolvedSsrOptions } from './options.ts'
import type { OverlayReporter } from './overlay.ts'

export const SSR_CHILD_ENV_KEY = 'KXED_VITE_SSR_CHILD'

const FORBIDDEN_MODULES = new Set([
  'fs',
  'fs/promises',
  'net',
  'http',
  'https',
  'http2',
  'dgram',
  'tls',
  'dns',
  'dns/promises',
  'os',
  'child_process',
  'cluster',
  'worker_threads',
  'vm',
  'module',
  'node:fs',
  'node:fs/promises',
  'node:net',
  'node:http',
  'node:https',
  'node:http2',
  'node:dgram',
  'node:tls',
  'node:dns',
  'node:dns/promises',
  'node:os',
  'node:child_process',
  'node:cluster',
  'node:worker_threads',
  'node:vm',
  'node:module',
  'node:process',
])

const IMPORT_PATTERNS = [/\bimport\s+(?:[^'"]*?\s+from\s+)?['"]([^'"]+)['"]/g, /\bexport\s+[^'"]*?\s+from\s+['"]([^'"]+)['"]/g, /\bimport\s*\(\s*['"]([^'"]+)['"]\s*\)/g, /\brequire\s*\(\s*['"]([^'"]+)['"]\s*\)/g]

export function scanSsrForbiddenImports(source: string): string[] {
  const found = new Set<string>()
  for (const pattern of IMPORT_PATTERNS) {
    pattern.lastIndex = 0
    for (const match of source.matchAll(pattern)) {
      const spec = match[1]?.trim()
      if (spec && FORBIDDEN_MODULES.has(spec)) {
        found.add(spec)
      }
    }
  }
  return [...found].sort()
}

export interface SsrBuildIdResult {
  buildId: string
  ssrSha256: string
  files: Record<string, string>
}

export async function writeSsrBuildId(ssrBundlePath: string, outDir: string, webDir?: string): Promise<SsrBuildIdResult> {
  const ssrBytes = await fsp.readFile(ssrBundlePath)
  const ssrSha256 = crypto.createHash('sha256').update(ssrBytes).digest('hex')
  const fileName = path.basename(ssrBundlePath)
  const files: Record<string, string> = {
    [`server/${fileName}`]: ssrSha256,
  }
  if (webDir) {
    const indexPath = path.join(webDir, 'index.html')
    try {
      const indexBytes = await fsp.readFile(indexPath)
      files['web/index.html'] = crypto.createHash('sha256').update(indexBytes).digest('hex')
    } catch {
      // web/index.html 尚未产出时仅校验 server/ssr.js。
    }
  }
  const buildId = ssrSha256.slice(0, 16)
  const entry = `server/${fileName}`
  const payload = JSON.stringify({ buildId, ssrSha256, entry, files }, null, 2) + '\n'
  await atomicWriteIfChanged(path.join(outDir, 'build-id'), payload)
  return { buildId, ssrSha256, files }
}

export interface SsrOfflineCheckParams {
  ssrBundlePath: string
  outDir: string
  webDir?: string
  check: KxedSsrCheckMode
  checkCommand?: readonly string[]
  binPath?: string
  cwd: string
  env: Record<string, string>
}

export async function runSsrOfflineCheck(params: SsrOfflineCheckParams): Promise<SsrBuildIdResult> {
  const source = await fsp.readFile(params.ssrBundlePath, 'utf8')
  const forbidden = scanSsrForbiddenImports(source)
  if (forbidden.length > 0) {
    throw new Error(`[kxed] SSR 产物 (${params.ssrBundlePath}) 包含 QuickJS 沙箱禁止的 Node/系统导入：${forbidden.join(', ')}`)
  }

  const buildInfo = await writeSsrBuildId(params.ssrBundlePath, params.outDir, params.webDir)

  if (params.check === false || params.check === 'static') {
    return buildInfo
  }

  const cmd = params.checkCommand ? [...params.checkCommand] : params.binPath ? [params.binPath, 'web-ssr', 'check'] : null
  if (!cmd) {
    if (params.check === 'full') {
      throw new Error('[kxed] ssr.check="full" 需要配置 backend.bin 或 ssr.checkCommand 以运行离线 QuickJS 冒烟校验')
    }
    return buildInfo
  }

  const result = await runCommandCapture(cmd[0], [...cmd.slice(1), params.ssrBundlePath], params.cwd, params.env)
  if (result.code !== 0) {
    const detail = result.stderr.trim() || result.stdout.trim() || `退出码 ${String(result.code)}`
    throw new Error(`[kxed] SSR 离线 QuickJS 冒烟校验失败：${detail}`)
  }

  return buildInfo
}

export interface SsrWatchDeps {
  root: string
  ssr: ResolvedSsrOptions
  webDir?: string
  overlay: OverlayReporter
  getServer: () => ViteDevServer | null
  log: (msg: string) => void
  warn: (msg: string) => void
  error: (msg: string) => void
}

export class SsrWatchSupervisor {
  private readonly deps: SsrWatchDeps
  private child: ChildProcess | null = null
  private watcher: fs.FSWatcher | null = null
  private debounceTimer: ReturnType<typeof setTimeout> | null = null
  private stopped = false

  constructor(deps: SsrWatchDeps) {
    this.deps = deps
  }

  start(): void {
    if (this.stopped || this.child) return
    const { root, ssr } = this.deps
    const argv = ssr.watchCommand ? [...ssr.watchCommand] : resolveViteWatchCommand(root, ssr)

    const env = { ...process.env, [SSR_CHILD_ENV_KEY]: '1' }
    const child = spawn(argv[0], argv.slice(1), {
      cwd: root,
      env,
      detached: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    this.child = child

    if (child.stdout) {
      const rl = readline.createInterface({ input: child.stdout })
      rl.on('line', (line) => {
        if (line.trim()) this.deps.log(`[kxed-ssr] ${line}`)
      })
    }
    if (child.stderr) {
      const rl = readline.createInterface({ input: child.stderr })
      rl.on('line', (line) => {
        if (line.trim()) this.deps.warn(`[kxed-ssr] ${line}`)
      })
    }
    child.once('error', (err) => {
      const msg = `[kxed] 无法启动 SSR watch (${argv.join(' ')})：${err.message}`
      this.deps.error(msg)
      this.deps.overlay.sendError(this.deps.getServer(), msg)
    })
    child.once('exit', (code) => {
      if (this.child === child) this.child = null
      if (!this.stopped && code !== 0 && code !== null) {
        const msg = `[kxed] SSR watch 异常退出（退出码 ${String(code)}）`
        this.deps.error(msg)
        this.deps.overlay.sendError(this.deps.getServer(), msg)
      }
    })

    this.watchBundleOutput()
  }

  private watchBundleOutput(): void {
    const { ssr } = this.deps
    fs.mkdirSync(ssr.outDir, { recursive: true })
    const bundlePath = path.join(ssr.outDir, ssr.fileName)
    const scheduleNotify = () => {
      if (this.stopped) return
      if (this.debounceTimer) clearTimeout(this.debounceTimer)
      this.debounceTimer = setTimeout(() => {
        void this.notifyReload(bundlePath)
      }, 60)
    }

    try {
      this.watcher = fs.watch(ssr.outDir, (_event, changedName) => {
        if (!changedName || changedName === ssr.fileName) {
          scheduleNotify()
        }
      })
    } catch {
      // 目录不可监听时忽略
    }
  }

  private async notifyReload(bundlePath: string): Promise<void> {
    if (this.stopped || !fs.existsSync(bundlePath)) return
    try {
      const source = await fsp.readFile(bundlePath, 'utf8')
      const forbidden = scanSsrForbiddenImports(source)
      if (forbidden.length > 0) {
        const msg = `[kxed] SSR 开发产物包含禁止导入：${forbidden.join(', ')}`
        this.deps.error(msg)
        this.deps.overlay.sendError(this.deps.getServer(), msg)
        return
      }
      const { buildId } = await writeSsrBuildId(bundlePath, this.deps.ssr.outDir, this.deps.webDir)
      this.deps.ssr.onReload?.(bundlePath, buildId)
      const server = this.deps.getServer()
      server?.ws.send({ type: 'custom', event: 'kxed:ssr-reload', data: { bundlePath, buildId } })
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err)
      this.deps.warn(`[kxed] SSR 热重载核验失败：${msg}`)
    }
  }

  async stop(): Promise<void> {
    this.stopped = true
    if (this.debounceTimer) {
      clearTimeout(this.debounceTimer)
      this.debounceTimer = null
    }
    this.watcher?.close()
    this.watcher = null
    const child = this.child
    if (!child || child.exitCode !== null || !child.pid) {
      this.child = null
      return
    }
    const pid = child.pid
    await new Promise<void>((resolve) => {
      let done = false
      const finish = () => {
        if (done) return
        done = true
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
      }, 5000)
      try {
        process.kill(-pid, 'SIGTERM')
      } catch {
        finish()
      }
    })
  }

  killSync(): void {
    this.stopped = true
    this.watcher?.close()
    this.watcher = null
    const pid = this.child?.pid
    if (!pid) return
    try {
      process.kill(-pid, 'SIGKILL')
    } catch {
      try {
        this.child?.kill('SIGKILL')
      } catch {
        // ignore
      }
    }
    this.child = null
  }
}

function resolveViteWatchCommand(root: string, ssr: ResolvedSsrOptions): string[] {
  const binName = process.platform === 'win32' ? 'vite.cmd' : 'vite'
  const localVite = path.join(root, 'node_modules', '.bin', binName)
  const exe = fs.existsSync(localVite) ? localVite : 'vite'
  return [exe, 'build', '--ssr', ssr.entry, '--outDir', ssr.outDir, '--watch']
}
