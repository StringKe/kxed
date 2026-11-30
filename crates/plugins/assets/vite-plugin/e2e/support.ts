import crypto from 'node:crypto'
import fs from 'node:fs/promises'
import http from 'node:http'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import type { Socket } from 'node:net'
import { EVENT_LIMIT_MS, POLL_INTERVAL_MS } from '../test/limits.ts'

export interface TempWorkspace {
  root: string
  configDir: string
  webDir: string
  addrFile: string
  typesOut: string
  cleanup: () => Promise<void>
}

export interface AddrInfo {
  pid: number
  http: string
}

export interface WsConnection {
  statusCode: number
  sendText: (text: string) => void
  readText: (timeoutMs?: number) => Promise<string>
  close: () => void
}

export function requireWebSpaBin(): string {
  const bin = process.env.KXED_TEST_VITE_BIN
  if (!bin) {
    throw new Error('缺少环境变量 KXED_TEST_VITE_BIN，请通过 `cargo xtask gate --only vite-integration` 运行')
  }
  return bin
}

export async function createTempWorkspace(prefix = 'kxed-vite-e2e-'): Promise<TempWorkspace> {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), prefix))
  const configDir = path.join(root, 'config')
  const webDir = path.join(root, 'web')
  const webSrcDir = path.join(webDir, 'src')
  const webDistDir = path.join(webDir, 'dist')
  await fs.mkdir(configDir, { recursive: true })
  await fs.mkdir(webSrcDir, { recursive: true })
  await fs.mkdir(webDistDir, { recursive: true })
  await fs.writeFile(path.join(configDir, 'reload.toml'), '# initial\n', 'utf8')
  await fs.writeFile(path.join(webDir, 'index.html'), '<!doctype html><html><body>kxed-e2e</body></html>\n', 'utf8')
  await fs.writeFile(path.join(webDistDir, 'index.html'), '<!doctype html><html><body>kxed-preview</body></html>\n', 'utf8')

  return {
    root,
    configDir,
    webDir,
    addrFile: path.join(root, 'addr.json'),
    typesOut: path.join(webSrcDir, 'kxed-rpc.ts'),
    cleanup: async () => {
      await fs.rm(root, { recursive: true, force: true })
    },
  }
}

export async function pollUntil<T>(probe: () => Promise<T | null | undefined> | T | null | undefined, timeoutMs: number, label: string): Promise<T> {
  const deadline = Date.now() + timeoutMs
  let lastError: unknown = null
  while (Date.now() <= deadline) {
    try {
      const value = await probe()
      if (value !== null && value !== undefined) return value
    } catch (err) {
      lastError = err
    }
    await new Promise((resolve) => setTimeout(resolve, POLL_INTERVAL_MS))
  }
  const detail = lastError instanceof Error ? `（最后错误：${lastError.message}）` : ''
  throw new Error(`等待 ${label} 超时（${timeoutMs}ms）${detail}`)
}

export async function readAddrInfo(addrFile: string): Promise<AddrInfo | null> {
  try {
    const raw = await fs.readFile(addrFile, 'utf8')
    const parsed = JSON.parse(raw) as { pid?: unknown; http?: unknown }
    if (typeof parsed.pid === 'number' && typeof parsed.http === 'string') {
      return { pid: parsed.pid, http: parsed.http }
    }
    return null
  } catch {
    return null
  }
}

export function isProcessAlive(pid: number): boolean {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

export function isPortFree(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const server = net.createServer()
    server.once('error', () => resolve(false))
    server.listen(port, '127.0.0.1', () => {
      server.close(() => resolve(true))
    })
  })
}

export function extractPort(httpServer: { address: () => string | net.AddressInfo | null } | null): number {
  const addr = httpServer?.address()
  if (!addr || typeof addr === 'string') {
    throw new Error('Vite httpServer 未返回有效端口')
  }
  return addr.port
}

export function extractCookieHeader(response: Response): string {
  const getSetCookie = (response.headers as Headers & { getSetCookie?: () => string[] }).getSetCookie
  const list = typeof getSetCookie === 'function' ? getSetCookie.call(response.headers) : []
  if (list.length === 0) {
    const single = response.headers.get('set-cookie')
    if (single) list.push(single)
  }
  return list
    .map((item) => item.split(';', 1)[0]?.trim() ?? '')
    .filter((item) => item.length > 0)
    .join('; ')
}

function encodeClientTextFrame(text: string): Buffer {
  const payload = Buffer.from(text, 'utf8')
  const mask = crypto.randomBytes(4)
  const len = payload.length
  const header = len < 126 ? Buffer.from([0x81, 0x80 | len]) : Buffer.from([0x81, 0x80 | 126, (len >> 8) & 0xff, len & 0xff])
  const masked = Buffer.alloc(len)
  for (let i = 0; i < len; i += 1) {
    masked[i] = payload[i] ^ mask[i % 4]
  }
  return Buffer.concat([header, mask, masked])
}

function decodeServerFrames(buf: Buffer): { messages: string[]; rest: Buffer } {
  const messages: string[] = []
  let offset = 0
  while (offset + 2 <= buf.length) {
    const opcode = buf[offset] & 0x0f
    const masked = (buf[offset + 1] & 0x80) !== 0
    let len = buf[offset + 1] & 0x7f
    let headerLen = 2
    if (len === 126) {
      if (offset + 4 > buf.length) break
      len = buf.readUInt16BE(offset + 2)
      headerLen = 4
    } else if (len === 127) {
      if (offset + 10 > buf.length) break
      len = Number(buf.readBigUInt64BE(offset + 2))
      headerLen = 10
    }
    const maskLen = masked ? 4 : 0
    const frameLen = headerLen + maskLen + len
    if (offset + frameLen > buf.length) break
    const payload = buf.subarray(offset + headerLen + maskLen, offset + frameLen)
    if (opcode === 0x1) {
      messages.push(payload.toString('utf8'))
    }
    offset += frameLen
  }
  return { messages, rest: buf.subarray(offset) }
}

export function openWs(params: { host: string; port: number; path: string; origin: string; cookie?: string; protocol?: string }): Promise<WsConnection> {
  return new Promise((resolve, reject) => {
    const key = crypto.randomBytes(16).toString('base64')
    const headers: Record<string, string> = {
      Connection: 'Upgrade',
      Upgrade: 'websocket',
      'Sec-WebSocket-Version': '13',
      'Sec-WebSocket-Key': key,
      Origin: params.origin,
    }
    if (params.protocol) headers['Sec-WebSocket-Protocol'] = params.protocol
    if (params.cookie) headers.Cookie = params.cookie

    const req = http.request({ host: params.host, port: params.port, path: params.path, method: 'GET', headers })
    req.once('error', reject)
    req.once('response', (res) => {
      res.resume()
      resolve({
        statusCode: res.statusCode ?? 0,
        sendText: () => {
          throw new Error(`WebSocket 未升级成功（状态码 ${String(res.statusCode)}）`)
        },
        readText: () => Promise.reject(new Error(`WebSocket 未升级成功（状态码 ${String(res.statusCode)}）`)),
        close: () => {
          req.destroy()
        },
      })
    })
    req.once('upgrade', (_res, socket: Socket, head: Buffer) => {
      let buffer: Buffer = Buffer.from(head)
      const queue: string[] = []
      const waiters: ((msg: string) => void)[] = []

      const drain = () => {
        const parsed = decodeServerFrames(buffer)
        buffer = Buffer.from(parsed.rest)
        for (const msg of parsed.messages) {
          const waiter = waiters.shift()
          if (waiter) waiter(msg)
          else queue.push(msg)
        }
      }
      socket.on('data', (chunk: Buffer) => {
        buffer = Buffer.concat([buffer, chunk])
        drain()
      })
      drain()

      resolve({
        statusCode: 101,
        sendText: (text: string) => {
          socket.write(encodeClientTextFrame(text))
        },
        readText: (timeoutMs = EVENT_LIMIT_MS) => {
          const immediate = queue.shift()
          if (immediate !== undefined) return Promise.resolve(immediate)
          return new Promise((resMsg, rejMsg) => {
            const timer = setTimeout(() => {
              const idx = waiters.indexOf(onMsg)
              if (idx !== -1) waiters.splice(idx, 1)
              rejMsg(new Error(`等待 WebSocket 文本帧超时（${timeoutMs}ms）`))
            }, timeoutMs)
            const onMsg = (msg: string) => {
              clearTimeout(timer)
              resMsg(msg)
            }
            waiters.push(onMsg)
          })
        },
        close: () => {
          socket.destroy()
        },
      })
    })
    req.end()
  })
}
