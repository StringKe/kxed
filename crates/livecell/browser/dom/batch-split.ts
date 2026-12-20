import type { RestoreLimits } from '../client/page-restore'
import type { WireUpdate } from '../protocol'
import { utf8Bytes } from '../protocol/json'
import { DEFAULT_RESTORE_OPERATIONS } from '../protocol/limits'
import { FIELD_PREFIX } from './field-path'

const MAX_CLIENT_MESSAGE_BYTES = 64 * 1024
// 凭据、页面号、事件号与目标这些不随批次增长的部分，实际不到 1 KiB。
const ENVELOPE_BYTES = 2 * 1024

export function batchLimits(operations?: number, requestBytes = MAX_CLIENT_MESSAGE_BYTES): RestoreLimits {
  return { operations: operations ?? DEFAULT_RESTORE_OPERATIONS, requestBytes: requestBytes - Math.min(ENVELOPE_BYTES, Math.ceil(requestBytes / 4)) }
}

export function batchBytes(updates: readonly WireUpdate[], params: readonly unknown[] = [], metadata: Record<string, unknown> = {}): number {
  return utf8Bytes(JSON.stringify({ updates, params, metadata }))
}

const isUiState = (update: WireUpdate) => update.path.startsWith(FIELD_PREFIX + '$')

// 一次动作按上限拆成的各条消息所带的字段更新，按发送顺序排列，最后一项属于动作本身；没超限时只有这一项。
// 单个更新或动作参数自己就装不进一条消息时返回 null：拆不动，整批都不能发。
export function splitBatch(updates: WireUpdate[], params: readonly unknown[], metadata: Record<string, unknown>, limits: RestoreLimits): WireUpdate[][] | null {
  if (updates.length + 1 <= limits.operations && batchBytes(updates, params, metadata) <= limits.requestBytes) return [updates]
  if (batchBytes([], params, metadata) > limits.requestBytes) return null
  const envelope = batchBytes([])
  const batches: WireUpdate[][] = []
  let bytes = 0
  // 界面状态先送：前几条的回执就会重渲染页面，服务端那时还不知道抽屉开着，会把正在提交的抽屉收起来。
  const ordered = [...updates.filter(isUiState), ...updates.filter((update) => !isUiState(update))]
  for (const update of ordered) {
    const size = utf8Bytes(JSON.stringify(update))
    if (envelope + size > limits.requestBytes) return null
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
