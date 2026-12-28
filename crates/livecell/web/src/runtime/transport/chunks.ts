import { MAX_RESPONSE_BYTES, MAX_RESPONSE_CHUNKS } from '#runtime/protocol/limits'

interface ChunkFrame {
  $kxed: 'chunk'
  id: string
  index: number
  total: number
  encoding: 'base64'
  data: string
}

interface PendingChunks {
  parts: Array<string | undefined>
  received: number
  characters: number
}

const MAX_BASE64_CHARACTERS = Math.ceil(MAX_RESPONSE_BYTES / 3) * 4
// 分组重复的正则在大输入上会耗尽回溯栈，字母表与长度分开校验保持线性。
const BASE64 = /^[A-Za-z0-9+/]*={0,2}$/
const isBase64 = (data: string) => data.length % 4 === 0 && BASE64.test(data)

export class MessageAssembler {
  private readonly pending = new Map<string, PendingChunks>()

  accept(value: unknown): { handled: boolean; value?: unknown } {
    if (!this.isChunk(value)) return { handled: false, value }
    const chunk = value
    let pending = this.pending.get(chunk.id)
    if (!pending) {
      pending = { parts: Array.from({ length: chunk.total }, () => undefined), received: 0, characters: 0 }
      this.pending.set(chunk.id, pending)
    } else if (pending.parts.length !== chunk.total) {
      throw new Error('Livecell chunk count changed during transfer')
    }
    const previous = pending.parts[chunk.index]
    if (previous !== undefined && previous !== chunk.data) throw new Error('Livecell chunk content changed during transfer')
    if (previous === undefined) {
      pending.parts[chunk.index] = chunk.data
      pending.received += 1
      pending.characters += chunk.data.length
    }
    if (pending.characters > MAX_BASE64_CHARACTERS) {
      this.pending.delete(chunk.id)
      throw new Error('Livecell chunked response exceeds the browser limit')
    }
    if (pending.received !== chunk.total) return { handled: true }
    this.pending.delete(chunk.id)
    return { handled: true, value: JSON.parse(new TextDecoder().decode(this.decode(pending.parts as string[]))) }
  }

  clear() {
    this.pending.clear()
  }

  private isChunk(value: unknown): value is ChunkFrame {
    if (!value || typeof value !== 'object' || (value as ChunkFrame).$kxed !== 'chunk') return false
    const chunk = value as ChunkFrame
    if (!/^[0-9a-f]+-[0-9a-f]+$/.test(chunk.id) || chunk.encoding !== 'base64' || !Number.isInteger(chunk.index) || !Number.isInteger(chunk.total) || chunk.total < 1 || chunk.total > MAX_RESPONSE_CHUNKS || chunk.index < 0 || chunk.index >= chunk.total || typeof chunk.data !== 'string' || !isBase64(chunk.data))
      throw new Error('Invalid Livecell chunk frame')
    return true
  }

  // 服务端逐块独立编码，每块单独 atob 后按序拼接字节，不假设块边界落在 3 字节对齐处。
  private decode(parts: string[]) {
    const binaries = parts.map((part) => atob(part))
    const bytes = new Uint8Array(binaries.reduce((total, binary) => total + binary.length, 0))
    let offset = 0
    for (const binary of binaries) {
      for (let index = 0; index < binary.length; index += 1) bytes[offset++] = binary.charCodeAt(index)
    }
    return bytes
  }
}
