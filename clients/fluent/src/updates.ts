import { verifyAsync } from '@noble/ed25519'
import { parseLocale } from './locale.js'

export const MESSAGE_INDEX_FORMAT = 1
export const DEFAULT_MESSAGE_PACK_ID = 'messages'

export interface MessageFile {
  readonly file: string
  readonly sha256: string
  readonly size: number
}

/** 一次文案发布的索引，由服务端 `kxed-i18n` 生成。适用范围按客户端构建号判断，两端都含。 */
export interface MessageIndex {
  readonly format: number
  readonly build: number
  readonly minClientBuild: number
  readonly maxClientBuild?: number
  readonly locales: Readonly<Record<string, MessageFile>>
}

export interface MessageStorage {
  get(key: string): Promise<string | null> | string | null
  set(key: string, value: string): Promise<void> | void
  remove(key: string): Promise<void> | void
}

export type MessageUpdateReason =
  | 'bad_signature'
  | 'bad_digest'
  | 'bad_index'
  | 'client_out_of_range'
  | 'older_build'
  | 'unavailable'

export class MessageUpdateError extends Error {
  constructor(
    readonly reason: MessageUpdateReason,
    message: string,
    options?: ErrorOptions,
  ) {
    super(message, options)
    this.name = 'MessageUpdateError'
  }
}

export interface MessageUpdateSource {
  /** 读取上次换上的索引；没有、损坏或已不适用于当前客户端时返回 `undefined`。 */
  restore(): Promise<MessageIndex | undefined>
  /** 拉取最新索引；服务端没有发布过时返回 `undefined`。 */
  latest(currentBuild: number | undefined): Promise<MessageIndex | undefined>
  /** 取一种语言的 FTL，内容必须与索引里的摘要一致。 */
  load(file: MessageFile): Promise<string>
  /** 记下已经换上的索引，并清掉它不再引用的文件。 */
  commit(index: MessageIndex): Promise<void>
}

export interface DeliveryMessagesOptions {
  /** Delivery 的渠道地址，例如 `https://example.com/_delivery/updates/shop/stable`。 */
  channelUrl: string
  /** `DeliveryHandle::public_key_base64()` 给出的公钥。 */
  publicKeyBase64: string
  /** 当前客户端的构建号，用来判断文案包是否适用。 */
  clientBuild: number
  packId?: string
  storage?: MessageStorage
  fetch?: (url: string, init?: RequestInit) => Promise<Response>
  /** 单个请求的时限，默认 10 秒。 */
  timeoutMs?: number
}

const encoder = new TextEncoder()
const decoder = new TextDecoder('utf-8', { fatal: true })

function decodeBase64(text: string): Uint8Array {
  return Uint8Array.from(atob(text.trim()), (char) => char.charCodeAt(0))
}

async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', bytes)
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('')
}

function isBuild(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
}

function isMessageFile(value: unknown): value is MessageFile {
  if (!value || typeof value !== 'object') return false
  const { file, sha256, size } = value as Record<string, unknown>
  return (
    typeof file === 'string' &&
    /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(file) &&
    typeof sha256 === 'string' &&
    /^[0-9a-f]{64}$/.test(sha256) &&
    isBuild(size)
  )
}

export function parseMessageIndex(text: string): MessageIndex {
  let raw: unknown
  try {
    raw = JSON.parse(text)
  } catch (cause) {
    throw new MessageUpdateError('bad_index', 'message index is not JSON', { cause })
  }
  const index = (raw ?? {}) as Partial<Record<keyof MessageIndex, unknown>>
  const locales = index.locales
  const valid =
    index.format === MESSAGE_INDEX_FORMAT &&
    isBuild(index.build) &&
    isBuild(index.minClientBuild) &&
    (index.maxClientBuild === undefined || isBuild(index.maxClientBuild)) &&
    !!locales &&
    typeof locales === 'object' &&
    Object.entries(locales).every(([tag, file]) => parseLocale(tag) === tag && isMessageFile(file))
  if (!valid) throw new MessageUpdateError('bad_index', 'message index has an unsupported shape')
  return raw as MessageIndex
}

export function indexFitsClient(index: MessageIndex, clientBuild: number): boolean {
  return clientBuild >= index.minClientBuild && clientBuild <= (index.maxClientBuild ?? Number.MAX_SAFE_INTEGER)
}

/** 从 Delivery 的分包读取文案。信任链：公钥验 `pack.json`，它的摘要验索引，索引里的摘要验每个语言文件。 */
export function createDeliveryMessages(options: DeliveryMessagesOptions): MessageUpdateSource {
  const packId = options.packId ?? DEFAULT_MESSAGE_PACK_ID
  const packUrl = `${options.channelUrl.replace(/\/+$/, '')}/packs/${encodeURIComponent(packId)}`
  const publicKey = decodeBase64(options.publicKeyBase64)
  const request = options.fetch ?? ((url: string, init?: RequestInit) => fetch(url, init))
  const timeoutMs = options.timeoutMs ?? 10_000
  const { storage } = options
  const storagePrefix = `kxed:messages:${packUrl}`
  const indexKey = `${storagePrefix}:index`
  const fileKey = (sha256: string) => `${storagePrefix}:file:${sha256}`

  const download = async (path: string, cache: RequestCache): Promise<Uint8Array<ArrayBuffer> | undefined> => {
    // 不用 AbortSignal.timeout：旧版安卓 WebView 没有它。
    const abort = new AbortController()
    const timer = setTimeout(() => abort.abort(), timeoutMs)
    try {
      const response = await request(`${packUrl}/${path}`, { cache, signal: abort.signal })
      if (response.status === 404) return undefined
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      return new Uint8Array(await response.arrayBuffer())
    } catch (cause) {
      throw new MessageUpdateError('unavailable', `cannot download ${path}`, { cause })
    } finally {
      clearTimeout(timer)
    }
  }

  const downloadVerified = async (file: string, sha256: string): Promise<string> => {
    const bytes = await download(`assets/${encodeURIComponent(file)}`, 'default')
    if (!bytes) throw new MessageUpdateError('unavailable', `${file} is not published`)
    if ((await sha256Hex(bytes)) !== sha256.toLowerCase()) {
      throw new MessageUpdateError('bad_digest', `${file} does not match its signed digest`)
    }
    return decoder.decode(bytes)
  }

  const verify = async (bytes: Uint8Array<ArrayBuffer>, signature: Uint8Array): Promise<boolean> => {
    try {
      return await verifyAsync(decodeBase64(decoder.decode(signature)), bytes, publicKey)
    } catch {
      return false
    }
  }

  const readIndex = async (): Promise<MessageIndex | undefined> => {
    const text = await storage?.get(indexKey)
    if (!text) return undefined
    try {
      return parseMessageIndex(text)
    } catch {
      return undefined
    }
  }

  return {
    async restore() {
      const index = await readIndex()
      return index && indexFitsClient(index, options.clientBuild) ? index : undefined
    },

    async latest(currentBuild) {
      const [manifestBytes, signature] = await Promise.all([
        download('pack.json', 'no-cache'),
        download('pack.json.sig', 'no-cache'),
      ])
      if (!manifestBytes) return undefined
      if (!signature || !(await verify(manifestBytes, signature))) {
        throw new MessageUpdateError('bad_signature', 'pack.json is not signed by the configured key')
      }
      const manifest = JSON.parse(decoder.decode(manifestBytes)) as {
        id: string
        build: number
        url: string
        sha256: string
      }
      if (manifest.id !== packId) throw new MessageUpdateError('bad_index', `unexpected pack ${manifest.id}`)
      // 旧清单的签名同样有效，只能靠构建号挡住重放。
      if (currentBuild !== undefined && manifest.build < currentBuild) {
        throw new MessageUpdateError('older_build', `build ${manifest.build} is older than ${currentBuild}`)
      }
      const index = parseMessageIndex(await downloadVerified(manifest.url.replace(/^assets\//, ''), manifest.sha256))
      if (index.build !== manifest.build) {
        throw new MessageUpdateError('bad_index', 'message index and pack.json disagree on the build')
      }
      if (!indexFitsClient(index, options.clientBuild)) {
        throw new MessageUpdateError('client_out_of_range', `build ${index.build} is not for this client`)
      }
      return index
    },

    async load(file) {
      const cached = await storage?.get(fileKey(file.sha256))
      if (cached != null && (await sha256Hex(encoder.encode(cached))) === file.sha256) return cached
      const text = await downloadVerified(file.file, file.sha256)
      try {
        await storage?.set(fileKey(file.sha256), text)
      } catch {
        // 存储已满或被禁用时只影响下次启动，本次照常使用。
      }
      return text
    },

    async commit(index) {
      if (!storage) return
      const previous = await readIndex()
      try {
        await storage.set(indexKey, JSON.stringify(index))
      } catch {
        return
      }
      const kept = new Set(Object.values(index.locales).map((file) => file.sha256))
      for (const { sha256 } of Object.values(previous?.locales ?? {})) {
        if (!kept.has(sha256)) await storage.remove(fileKey(sha256))
      }
    },
  }
}
