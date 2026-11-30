import { spawn } from 'node:child_process'
import readline from 'node:readline'

export interface BinArtifact {
  executable: string
  targetName: string
  packageId: string
}

export type CargoBuildEvent = { kind: 'artifact'; artifact: BinArtifact } | { kind: 'diagnostic'; level: string; rendered: string } | { kind: 'finished'; success: boolean }

export interface BuildResult {
  executable: string
  diagnostics: string[]
}

export function parseCargoBuildMessage(line: string): CargoBuildEvent | null {
  const trimmed = line.trim()
  if (!trimmed.startsWith('{')) return null
  try {
    const msg = JSON.parse(trimmed) as Record<string, unknown>
    if (msg.reason === 'compiler-artifact') {
      const executable = msg.executable
      const target = msg.target as Record<string, unknown> | undefined
      const kinds = Array.isArray(target?.kind) ? target.kind : []
      if (typeof executable === 'string' && kinds.includes('bin')) {
        return {
          kind: 'artifact',
          artifact: {
            executable,
            targetName: typeof target?.name === 'string' ? target.name : '',
            packageId: typeof msg.package_id === 'string' ? msg.package_id : '',
          },
        }
      }
      return null
    }
    if (msg.reason === 'compiler-message') {
      const inner = msg.message as Record<string, unknown> | undefined
      const level = typeof inner?.level === 'string' ? inner.level : 'note'
      const rendered = typeof inner?.rendered === 'string' ? inner.rendered : typeof inner?.message === 'string' ? inner.message : ''
      if (rendered) {
        return { kind: 'diagnostic', level, rendered }
      }
      return null
    }
    if (msg.reason === 'build-finished') {
      return { kind: 'finished', success: Boolean(msg.success) }
    }
    return null
  } catch {
    return null
  }
}

export function selectBinExecutable(artifacts: readonly BinArtifact[], requestedPackage?: string): string {
  if (artifacts.length === 0) {
    throw new Error('[kxed] cargo build 未产出任何 bin 可执行文件，请检查 Cargo.toml 或 backend.build')
  }
  if (artifacts.length === 1) {
    return artifacts[0].executable
  }
  if (requestedPackage) {
    const matched = artifacts.find((item) => item.targetName === requestedPackage || item.packageId.includes(`/${requestedPackage}#`) || item.packageId.startsWith(`${requestedPackage} `))
    if (matched) return matched.executable
    const names = artifacts.map((item) => item.targetName || item.executable).join(', ')
    throw new Error(`[kxed] 未找到指定包 "${requestedPackage}" 的可执行文件，候选 bin：${names}`)
  }
  const names = artifacts.map((item) => item.targetName || item.executable).join(', ')
  throw new Error(`[kxed] 检测到多个 bin 目标（${names}），请在插件选项中指定 backend.package`)
}

export function buildCargoArgv(baseCommand: readonly string[], pkg?: string): string[] {
  const argv = [...baseCommand]
  if (argv.length === 0) {
    throw new Error('[kxed] backend.build 不能为空')
  }
  const hasMessageFormat = argv.some((arg) => arg === '--message-format' || arg.startsWith('--message-format='))
  if (!hasMessageFormat) {
    argv.push('--message-format=json-render-diagnostics')
  }
  if (pkg && !argv.includes('-p') && !argv.includes('--package')) {
    argv.push('-p', pkg)
  }
  return argv
}

export interface RunCargoBuildParams {
  cwd: string
  command: readonly string[]
  pkg?: string
  env: Record<string, string>
  signal?: AbortSignal
  onOutput?: (text: string) => void
}

export function runCargoBuild(params: RunCargoBuildParams): Promise<BuildResult> {
  const argv = buildCargoArgv(params.command, params.pkg)
  return new Promise((resolve, reject) => {
    const child = spawn(argv[0], argv.slice(1), {
      cwd: params.cwd,
      env: params.env,
      stdio: ['ignore', 'pipe', 'pipe'],
    })

    const artifacts: BinArtifact[] = []
    const errorDiagnostics: string[] = []
    let aborted = false

    const onAbort = () => {
      aborted = true
      child.kill('SIGTERM')
    }
    params.signal?.addEventListener('abort', onAbort, { once: true })

    const rl = readline.createInterface({ input: child.stdout })
    rl.on('line', (line) => {
      const ev = parseCargoBuildMessage(line)
      if (!ev) return
      if (ev.kind === 'artifact') {
        artifacts.push(ev.artifact)
      } else if (ev.kind === 'diagnostic') {
        params.onOutput?.(ev.rendered)
        if (ev.level === 'error') {
          errorDiagnostics.push(ev.rendered)
        }
      }
    })

    child.stderr.on('data', (chunk: Buffer) => {
      params.onOutput?.(chunk.toString('utf8'))
    })

    child.once('error', (err) => {
      params.signal?.removeEventListener('abort', onAbort)
      rl.close()
      reject(new Error(`[kxed] 无法启动构建命令 "${argv[0]}"：${err.message}`))
    })

    child.once('close', (code) => {
      params.signal?.removeEventListener('abort', onAbort)
      rl.close()
      if (aborted) {
        reject(new Error('[kxed] 构建已取消'))
        return
      }
      if (code !== 0) {
        const detail = errorDiagnostics.join('\n') || `退出码 ${String(code)}`
        reject(new Error(`[kxed] cargo build 失败：\n${detail}`))
        return
      }
      try {
        const executable = selectBinExecutable(artifacts, params.pkg)
        resolve({ executable, diagnostics: errorDiagnostics })
      } catch (err) {
        reject(err instanceof Error ? err : new Error(String(err)))
      }
    })
  })
}

export interface WorkspaceMetadata {
  bins: string[]
  memberDirs: string[]
}

export async function readCargoMetadata(cwd: string, env: Record<string, string>): Promise<WorkspaceMetadata | null> {
  const result = await runCommandCapture('cargo', ['metadata', '--no-deps', '--format-version', '1'], cwd, env)
  if (result.code !== 0) return null
  try {
    const data = JSON.parse(result.stdout) as {
      workspace_members?: string[]
      packages?: { id: string; manifest_path: string; targets?: { name: string; kind: string[] }[] }[]
    }
    const memberSet = new Set(data.workspace_members ?? [])
    const bins: string[] = []
    const memberDirs: string[] = []
    for (const pkg of data.packages ?? []) {
      if (memberSet.size > 0 && !memberSet.has(pkg.id)) continue
      const dir = pkg.manifest_path.replace(/[/\\]Cargo\.toml$/, '')
      memberDirs.push(dir)
      for (const target of pkg.targets ?? []) {
        if (target.kind.includes('bin')) {
          bins.push(target.name)
        }
      }
    }
    return { bins, memberDirs }
  } catch {
    return null
  }
}

export async function checkBinaryCapabilities(binPath: string, expectedRev: string, env: Record<string, string>): Promise<{ warnings: string[]; errors: string[] }> {
  const warnings: string[] = []
  const errors: string[] = []

  const rpcTs = await runCommandCapture(binPath, ['rpc', 'ts', '--help'], undefined, env)
  if (rpcTs.code !== 0) {
    errors.push(`[kxed] 二进制 "${binPath}" 不支持 "rpc ts" 命令，请启用 kxed 的 "rpc-ts" feature（例如 backend.build 加 --features rpc-ts）`)
  }

  const rev = await runCommandCapture(binPath, ['vite', 'plugin', '--rev'], undefined, env)
  if (rev.code === 0) {
    const actual = rev.stdout.trim()
    if (actual && actual !== expectedRev) {
      warnings.push(`[kxed] 插件版本漂移：当前插件为 ${expectedRev}，二进制报告 ${actual}，请重跑 "./app vite plugin" 同步`)
    }
  }

  return { warnings, errors }
}

export function runCommandCapture(cmd: string, args: readonly string[], cwd: string | undefined, env: Record<string, string>, stdinData?: string): Promise<{ code: number | null; stdout: string; stderr: string }> {
  return new Promise((resolve) => {
    const child = spawn(cmd, [...args], { cwd, env, stdio: ['pipe', 'pipe', 'pipe'] })
    const outChunks: Buffer[] = []
    const errChunks: Buffer[] = []

    child.stdout.on('data', (chunk: Buffer) => outChunks.push(chunk))
    child.stderr.on('data', (chunk: Buffer) => errChunks.push(chunk))
    child.once('error', (err) => {
      resolve({ code: null, stdout: '', stderr: err.message })
    })
    child.once('close', (code) => {
      resolve({
        code,
        stdout: Buffer.concat(outChunks).toString('utf8'),
        stderr: Buffer.concat(errChunks).toString('utf8'),
      })
    })

    if (stdinData !== undefined) {
      child.stdin.end(stdinData)
    } else {
      child.stdin.end()
    }
  })
}
