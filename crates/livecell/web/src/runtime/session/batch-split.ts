import type { RestoreLimits } from './page-restore'
import type { WireUpdate } from '#runtime/protocol/index'
import { utf8Bytes } from '#runtime/protocol/json'
import { DEFAULT_RESTORE_OPERATIONS } from '#runtime/protocol/limits'
import { FIELD_PREFIX } from '#runtime/dom/field-path'

const MAX_CLIENT_MESSAGE_BYTES = 64 * 1024
// 凭据、页面号、事件号与目标这些不随批次增长的部分，实际不到 1 KiB。
const ENVELOPE_BYTES = 2 * 1024

export function batchLimits(operations?: number, requestBytes = MAX_CLIENT_MESSAGE_BYTES): RestoreLimits {
  return { operations: operations ?? DEFAULT_RESTORE_OPERATIONS, requestBytes: requestBytes - Math.min(ENVELOPE_BYTES, Math.ceil(requestBytes / 4)) }
}

export function batchBytes(updates: readonly WireUpdate[], params: readonly unknown[] = [], metadata: Record<string, unknown> = {}): number {
  return utf8Bytes(JSON.stringify({ updates, params, metadata }))
}

// 只有声明了 data-livecell-parts 的字段允许把一个值拆到多条消息里，服务端按同一声明拼接与限长。
export function longPaths(scope: ParentNode | null): Set<string> {
  const paths = new Set<string>()
  for (const element of scope ? scope.querySelectorAll<HTMLElement>('[data-livecell-parts]') : []) {
    const path = element.dataset.livecellModel || element.dataset.livecellBind
    if (path) paths.add(path)
  }
  return paths
}

// 一个码点写进 JSON 字符串后占的 UTF-8 字节数。
function encodedBytes(code: number): number {
  if (code === 0x22 || code === 0x5c) return 2
  if (code < 0x20) return code === 8 || code === 9 || code === 10 || code === 12 || code === 13 ? 2 : 6
  if (code < 0x80) return 1
  if (code < 0x800) return 2
  if (code >= 0xd800 && code <= 0xdfff) return 6
  return code < 0x10000 ? 3 : 4
}

// 按编码后的字节数切片，不切开代理对：单个代理写成 JSON 后服务端解析不了。
function valueParts(path: string, value: string, room: number): WireUpdate[] | null {
  const budget = room - utf8Bytes(JSON.stringify({ path, value: '', part: { index: 999_999, count: 999_999 } }))
  if (budget < 6) return null
  const chunks: string[] = []
  let start = 0
  let bytes = 0
  for (let index = 0; index < value.length;) {
    const code = value.codePointAt(index)!
    const size = encodedBytes(code)
    if (bytes + size > budget) {
      chunks.push(value.slice(start, index))
      start = index
      bytes = 0
    }
    bytes += size
    index += code > 0xffff ? 2 : 1
  }
  chunks.push(value.slice(start))
  return chunks.map((chunk, index) => ({ path, value: chunk, part: { index, count: chunks.length } }))
}

const isUiState = (update: WireUpdate) => update.path.startsWith(FIELD_PREFIX + '$')

// 一次动作按上限拆成的各条消息所带的字段更新，按发送顺序排列，最后一项属于动作本身；没超限时只有这一项。
// 动作参数或一个拆不开的更新自己就装不进一条消息时返回 null：整批都不能发。long 里的字符串值装不下时切成多条。
export function splitBatch(updates: WireUpdate[], params: readonly unknown[], metadata: Record<string, unknown>, limits: RestoreLimits, long: ReadonlySet<string> = new Set()): WireUpdate[][] | null {
  if (updates.length + 1 <= limits.operations && batchBytes(updates, params, metadata) <= limits.requestBytes) return [updates]
  if (batchBytes([], params, metadata) > limits.requestBytes) return null
  const envelope = batchBytes([])
  const batches: WireUpdate[][] = []
  let bytes = 0
  // 界面状态先送：前几条的回执就会重渲染页面，服务端那时还不知道抽屉开着，会把正在提交的抽屉收起来。
  const ordered = [...updates.filter(isUiState), ...updates.filter((update) => !isUiState(update))]
  for (const update of ordered) {
    const size = utf8Bytes(JSON.stringify(update))
    if (envelope + size > limits.requestBytes) {
      const parts = long.has(update.path) && typeof update.value === 'string' ? valueParts(update.path, update.value, limits.requestBytes - envelope) : null
      if (!parts) return null
      // 每一片独占一条消息，后面的更新另起一条。
      for (const part of parts) batches.push([part])
      bytes = limits.requestBytes
      continue
    }
    const batch = batches[batches.length - 1]
    // 同一条里每多一个更新，多一个逗号。
    if (batch && batch.length < limits.operations && bytes + 1 + size <= limits.requestBytes) {
      batch.push(update)
      bytes += 1 + size
    } else {
      batches.push([update])
      bytes = envelope + size
    }
  }
  return [...batches, []]
}
