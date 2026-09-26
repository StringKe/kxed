import { MAX_RESPONSE_BYTES, MAX_RESPONSE_CHUNKS } from '../protocol/limits'

interface ChunkFrame {
  $kxed: 'chunk'
  id: string
  index: number
  total: number
  encoding: 'hex'
  data: string
}

interface PendingChunks {
  parts: Array<string | undefined>
  received: number
  characters: number
}

const MAX_HEX_CHARACTERS = MAX_RESPONSE_BYTES * 2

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
    if (pending.characters > MAX_HEX_CHARACTERS) {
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
    if (!/^[0-9a-f]+-[0-9a-f]+$/.test(chunk.id) || chunk.encoding !== 'hex' || !Number.isInteger(chunk.index) || !Number.isInteger(chunk.total) || chunk.total < 1 || chunk.total > MAX_RESPONSE_CHUNKS || chunk.index < 0 || chunk.index >= chunk.total || chunk.data.length % 2 !== 0 || !/^[0-9a-f]*$/.test(chunk.data))
      throw new Error('Invalid Livecell chunk frame')
    return true
  }

  private decode(parts: string[]) {
    const characters = parts.reduce((total, part) => total + part.length, 0)
    const bytes = new Uint8Array(characters / 2)
    let offset = 0
    for (const part of parts) {
      for (let index = 0; index < part.length; index += 2) bytes[offset++] = (nibble(part.charCodeAt(index)) << 4) | nibble(part.charCodeAt(index + 1))
    }
    return bytes
  }
}

// isChunk 已限定为小写 hex，按字符码直接换算，避免每字节一次 slice 与 parseInt。
function nibble(code: number) {
  return code <= 57 ? code - 48 : code - 87
}
