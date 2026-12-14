import fs from 'node:fs/promises'
import http from 'node:http'
import https from 'node:https'
import path from 'node:path'
import { runCommandCapture } from './build.ts'
import type { TypesSource, TypesTarget } from './options.ts'
import type { ContractDiffSummary } from './overlay.ts'

export function extractApiVersion(source: string | null): string | null {
  if (!source) return null
  const match = /export\s+const\s+API_VERSION\s*=\s*(['"]?)([^'";\s]+)\1/.exec(source)
  return match ? match[2] : null
}

export function extractProcedureNames(source: string | null): Set<string> {
  const names = new Set<string>()
  if (!source) return names
  const pattern = /transport\.(?:call|stream)\(\s*['"]([^'"]+)['"]/g
  for (const match of source.matchAll(pattern)) {
    if (match[1]) names.add(match[1])
  }
  return names
}

export function diffContract(previous: string | null, next: string): ContractDiffSummary {
  const changed = previous === null ? true : Buffer.compare(Buffer.from(previous, 'utf8'), Buffer.from(next, 'utf8')) !== 0
  const prevVersion = extractApiVersion(previous)
  const nextVersion = extractApiVersion(next)
  const apiVersionChanged = prevVersion !== null && nextVersion !== null && prevVersion !== nextVersion

  const prevProcs = extractProcedureNames(previous)
  const nextProcs = extractProcedureNames(next)
  const added = [...nextProcs].filter((name) => !prevProcs.has(name)).sort()
  const removed = [...prevProcs].filter((name) => !nextProcs.has(name)).sort()

  return { changed, apiVersionChanged, added, removed }
}

export async function atomicWriteIfChanged(outPath: string, content: string): Promise<{ written: boolean; previous: string | null }> {
  let previousBuf: Buffer | null = null
  try {
    previousBuf = await fs.readFile(outPath)
  } catch {
    previousBuf = null
  }

  const nextBuf = Buffer.from(content, 'utf8')
  if (previousBuf && Buffer.compare(previousBuf, nextBuf) === 0) {
    return { written: false, previous: previousBuf.toString('utf8') }
  }

  const dir = path.dirname(outPath)
  await fs.mkdir(dir, { recursive: true })
  const tmpPath = `${outPath}.tmp-${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`
  try {
    await fs.writeFile(tmpPath, nextBuf)
    await fs.rename(tmpPath, outPath)
  } catch (err) {
    await fs.unlink(tmpPath).catch(() => undefined)
    throw err
  }
  return { written: true, previous: previousBuf ? previousBuf.toString('utf8') : null }
}

export interface GenerateContractParams {
  binPath: string
  source: TypesSource
  target: TypesTarget
  localDescribe?: string
  desktop?: string
  targetUrl?: string
  tokenEnv?: string
  env: Record<string, string>
}

export async function fetchDescribeHttp(targetUrl: string, token: string): Promise<string> {
  const url = `${targetUrl.replace(/\/+$/, '')}/_rpc/_describe`
  const client = url.startsWith('https://') ? https : http
  return new Promise((resolve, reject) => {
    const req = client.get(url, { headers: { Authorization: `Bearer ${token}` } }, (res) => {
      const chunks: Buffer[] = []
      res.on('data', (chunk: Buffer) => chunks.push(chunk))
      res.once('end', () => {
        const body = Buffer.concat(chunks).toString('utf8')
        if (res.statusCode !== 200) {
          reject(new Error(`[kxed] GET /_rpc/_describe 返回 HTTP ${String(res.statusCode)}`))
          return
        }
        resolve(body)
      })
    })
    req.once('error', (err) => reject(new Error(`[kxed] 请求 /_rpc/_describe 失败：${err.message}`)))
  })
}

export async function obtainDescribeJson(params: GenerateContractParams): Promise<string> {
  if (params.source === 'http') {
    if (!params.targetUrl) {
      throw new Error('[kxed] types.source="http" 需要可用的后端地址')
    }
    const tokenKey = params.tokenEnv
    const token = tokenKey ? params.env[tokenKey] : undefined
    if (!token) {
      throw new Error(`[kxed] types.source="http" 需要环境变量 ${tokenKey ?? '(未配置)'} 提供 Bearer token`)
    }
    return fetchDescribeHttp(params.targetUrl, token)
  }

  const described = await runCommandCapture(params.binPath, ['rpc', 'describe'], undefined, params.env)
  if (described.code !== 0) {
    throw new Error(`[kxed] "${params.binPath} rpc describe" 失败：${described.stderr.trim() || `退出码 ${String(described.code)}`}`)
  }
  return described.stdout
}

export async function generateContractSource(params: GenerateContractParams): Promise<string> {
  const describeJson = await obtainDescribeJson(params)
  const localDoc = params.localDescribe ?? params.desktop
  const args = ['rpc', 'ts', '--target', params.target, '-']
  if (localDoc) args.push(localDoc)
  args.push('-')

  const generated = await runCommandCapture(params.binPath, args, undefined, params.env, describeJson)
  if (generated.code !== 0) {
    throw new Error(`[kxed] "${params.binPath} rpc ts" 失败：${generated.stderr.trim() || `退出码 ${String(generated.code)}`}`)
  }
  return generated.stdout
}

export async function checkContract(params: { binPath: string; outPath: string; target: TypesTarget; localDescribe?: string; desktop?: string; env: Record<string, string> }): Promise<void> {
  const describeJson = await obtainDescribeJson({
    binPath: params.binPath,
    source: 'cli',
    target: params.target,
    localDescribe: params.localDescribe,
    desktop: params.desktop,
    env: params.env,
  })
  const localDoc = params.localDescribe ?? params.desktop
  const args = ['rpc', 'ts', '--target', params.target, '--check', '-']
  if (localDoc) args.push(localDoc)
  args.push(params.outPath)

  const checked = await runCommandCapture(params.binPath, args, undefined, params.env, describeJson)
  if (checked.code !== 0) {
    throw new Error(`[kxed] 合同校验失败（${params.outPath} 与后端不一致）：${checked.stderr.trim() || checked.stdout.trim() || `退出码 ${String(checked.code)}`}`)
  }
}

export async function syncContract(params: GenerateContractParams & { outPath: string }): Promise<ContractDiffSummary> {
  const nextSource = await generateContractSource(params)
  const { written, previous } = await atomicWriteIfChanged(params.outPath, nextSource)
  if (!written) {
    return { changed: false, apiVersionChanged: false, added: [], removed: [] }
  }
  return diffContract(previous, nextSource)
}
