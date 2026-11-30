import fs from 'node:fs/promises'
import http from 'node:http'
import net from 'node:net'

export interface AddrFileData {
  http: string
  ws: string | null
  tcp: Record<string, string>
  udp: Record<string, string>
  management: string | null
  fabric_cluster: string | null
  fabric_gossip: string | null
  pid: number
}

export function pickFreePort(host = '127.0.0.1'): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer()
    server.unref()
    server.once('error', reject)
    server.listen(0, host, () => {
      const address = server.address()
      if (!address || typeof address === 'string') {
        server.close(() => reject(new Error('[kxed] 无法分配本地空闲端口')))
        return
      }
      const { port } = address
      server.close((err) => {
        if (err) reject(err)
        else resolve(port)
      })
    })
  })
}

export function parseAddrFile(raw: string): AddrFileData | null {
  try {
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object') return null
    const obj = parsed as Record<string, unknown>
    if (typeof obj.http !== 'string' || typeof obj.pid !== 'number' || !Number.isInteger(obj.pid)) {
      return null
    }
    return {
      http: obj.http,
      ws: typeof obj.ws === 'string' ? obj.ws : null,
      tcp: isStringRecord(obj.tcp) ? obj.tcp : {},
      udp: isStringRecord(obj.udp) ? obj.udp : {},
      management: typeof obj.management === 'string' ? obj.management : null,
      fabric_cluster: typeof obj.fabric_cluster === 'string' ? obj.fabric_cluster : null,
      fabric_gossip: typeof obj.fabric_gossip === 'string' ? obj.fabric_gossip : null,
      pid: obj.pid,
    }
  } catch {
    return null
  }
}

function isStringRecord(value: unknown): value is Record<string, string> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false
  return Object.values(value).every((v) => typeof v === 'string')
}

export async function readAddrFile(filePath: string): Promise<AddrFileData | null> {
  try {
    const raw = await fs.readFile(filePath, 'utf8')
    return parseAddrFile(raw)
  } catch {
    return null
  }
}

export function toHttpUrl(addr: string): string {
  if (addr.startsWith('http://') || addr.startsWith('https://')) {
    return addr.replace(/\/+$/, '')
  }
  return `http://${addr}`
}

export function readyzUrl(addr: AddrFileData): string {
  const endpoint = addr.management ?? addr.http
  return `${toHttpUrl(endpoint)}/readyz`
}

export function probeReadyz(addr: AddrFileData, timeoutMs = 2_000): Promise<boolean> {
  const url = readyzUrl(addr)
  return new Promise((resolve) => {
    const req = http.get(url, { timeout: timeoutMs }, (res) => {
      res.resume()
      resolve(res.statusCode === 200)
    })
    req.once('timeout', () => {
      req.destroy()
      resolve(false)
    })
    req.once('error', () => resolve(false))
  })
}

export interface WaitReadyParams {
  addrFile: string
  expectedPid: number
  timeoutMs: number
  pollIntervalMs?: number
  isAlive: () => boolean
  signal?: AbortSignal
  probe?: (addr: AddrFileData) => Promise<boolean>
}

export async function waitForBackendReady(params: WaitReadyParams): Promise<AddrFileData> {
  const pollMs = params.pollIntervalMs ?? 50
  const deadline = Date.now() + params.timeoutMs
  const probe = params.probe ?? probeReadyz

  while (Date.now() < deadline) {
    if (params.signal?.aborted) {
      throw new Error('[kxed] 就绪等待已取消')
    }
    if (!params.isAlive()) {
      throw new Error(`[kxed] 后端进程 (pid=${params.expectedPid}) 在就绪前已退出`)
    }
    const addr = await readAddrFile(params.addrFile)
    if (addr && addr.pid === params.expectedPid) {
      const ok = await probe(addr)
      if (ok) return addr
    }
    await sleep(pollMs, params.signal)
  }

  throw new Error(`[kxed] 后端进程 (pid=${params.expectedPid}) 在 ${params.timeoutMs}ms 内未就绪`)
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new Error('[kxed] 操作已取消'))
      return
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    const onAbort = () => {
      clearTimeout(timer)
      reject(new Error('[kxed] 操作已取消'))
    }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
}
