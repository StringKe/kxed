import { hasOwn, LivecellResponseError, readArray, readBoolean, readRecord, readSafeInteger, readString } from './json'
import { MAX_HTML_BYTES, MAX_JSON_ARRAY_ITEMS, MAX_JSON_STRING_BYTES, MAX_WIRE_FIELD_BYTES } from './limits'

export type WireListKey = { UInt: number | string } | { Int: number | string } | { Str: string }

export interface WireTemplateDef {
  id: number
  html: string
  slot_count: number
}

export type WireKeyedPatchOp =
  | { Remove: { key: WireListKey } }
  | { Patch: { key: WireListKey; ops: WirePatchOp[] } }
  | { Replace: { key: WireListKey; html: string } }
  | { InsertBefore: { before_key: WireListKey | null; key: WireListKey; html: string } }
  | { MoveBefore: { before_key: WireListKey | null; key: WireListKey } }

export type WirePatchOp =
  | { SetText: { slot: number; text: string } }
  | { SetAttr: { slot: number; name: string; value: string; force: boolean } }
  | { RemoveAttr: { slot: number; name: string } }
  | { SetBoolProp: { slot: number; name: string; enabled: boolean } }
  | { ReplaceBlock: { slot: number; html: string } }
  | { PatchChild: { slot: number; ops: WirePatchOp[] } }
  | { KeyedList: { slot: number; ops: WireKeyedPatchOp[] } }
  | { RegionPatch: { target: string; html: string } }
  | { RegionInsert: { parent: string; before?: string | null; html: string } }
  | { RegionRemove: { target: string } }
  | { RegionMove: { parent: string; target: string; before?: string | null } }
  | { FullSync: { html: string } }

export interface WirePatchFrame {
  base_seq: number
  next_seq: number
  templates: WireTemplateDef[]
  ops: WirePatchOp[]
}

const MAX_U32 = 0xffffffff
const MAX_U64_STR = '18446744073709551615'
const MAX_I64_STR = '9223372036854775807'
const MIN_I64_ABS_STR = '9223372036854775808'
const UINT_STRING_RE = /^(?:0|[1-9][0-9]{0,19})$/
const INT_STRING_RE = /^-?(?:0|[1-9][0-9]{0,18})$/

function isDecimalWithin(digits: string, maxDigits: string): boolean {
  return digits.length < maxDigits.length || (digits.length === maxDigits.length && digits <= maxDigits)
}

function invalid(path: string, reason: string): never {
  throw new LivecellResponseError(path, reason)
}

export function decodePatchFrame(value: unknown, path: string): WirePatchFrame {
  const frame = readRecord(value, path, ['base_seq', 'next_seq', 'templates', 'ops'], ['base_seq', 'next_seq', 'ops'])
  const templates = hasOwn(frame, 'templates') ? readArray(frame.templates, `${path}.templates`, MAX_JSON_ARRAY_ITEMS).map((item, index) => decodeTemplateDef(item, `${path}.templates[${index}]`)) : []
  const ops = readArray(frame.ops, `${path}.ops`, MAX_JSON_ARRAY_ITEMS).map((item, index) => decodePatchOp(item, `${path}.ops[${index}]`))
  return {
    base_seq: readSafeInteger(frame.base_seq, `${path}.base_seq`, MAX_U32),
    next_seq: readSafeInteger(frame.next_seq, `${path}.next_seq`, MAX_U32),
    templates,
    ops,
  }
}

function decodeTemplateDef(value: unknown, path: string): WireTemplateDef {
  const tpl = readRecord(value, path, ['id', 'html', 'slot_count'])
  return {
    id: readSafeInteger(tpl.id, `${path}.id`, MAX_U32),
    html: readString(tpl.html, `${path}.html`, MAX_HTML_BYTES, true),
    slot_count: readSafeInteger(tpl.slot_count, `${path}.slot_count`, MAX_U32),
  }
}

function decodeListKey(value: unknown, path: string): WireListKey {
  const record = readRecord(value, path, ['UInt', 'Int', 'Str'], [])
  const keys = Object.keys(record)
  if (keys.length !== 1) invalid(path, 'must be a single-variant ListKey')
  const tag = keys[0]
  if (tag === 'UInt') {
    const raw = record.UInt
    if (typeof raw === 'string') {
      if (!UINT_STRING_RE.test(raw) || !isDecimalWithin(raw, MAX_U64_STR)) invalid(`${path}.UInt`, 'must be an unsigned 64-bit integer string')
      return { UInt: raw }
    }
    return { UInt: readSafeInteger(raw, `${path}.UInt`) }
  }
  if (tag === 'Int') {
    const raw = record.Int
    if (typeof raw === 'string') {
      if (!INT_STRING_RE.test(raw) || raw === '-0') invalid(`${path}.Int`, 'must be a signed 64-bit integer string')
      const within = raw.startsWith('-') ? isDecimalWithin(raw.slice(1), MIN_I64_ABS_STR) : isDecimalWithin(raw, MAX_I64_STR)
      if (!within) invalid(`${path}.Int`, 'must be a signed 64-bit integer string')
      return { Int: raw }
    }
    if (typeof raw !== 'number' || !Number.isSafeInteger(raw)) invalid(`${path}.Int`, 'must be a safe integer')
    return { Int: raw }
  }
  return { Str: readString(record.Str, `${path}.Str`, MAX_WIRE_FIELD_BYTES, true) }
}

function decodeOptionalListKey(value: unknown, path: string): WireListKey | null {
  if (value === null || value === undefined) return null
  return decodeListKey(value, path)
}

function decodeKeyedPatchOp(value: unknown, path: string): WireKeyedPatchOp {
  const record = readRecord(value, path, ['Remove', 'Patch', 'Replace', 'InsertBefore', 'MoveBefore'], [])
  const keys = Object.keys(record)
  if (keys.length !== 1) invalid(path, 'must be a single-variant KeyedPatchOp')
  const tag = keys[0]
  const innerPath = `${path}.${tag}`
  if (tag === 'Remove') {
    const inner = readRecord(record.Remove, innerPath, ['key'])
    return { Remove: { key: decodeListKey(inner.key, `${innerPath}.key`) } }
  }
  if (tag === 'Patch') {
    const inner = readRecord(record.Patch, innerPath, ['key', 'ops'])
    const ops = readArray(inner.ops, `${innerPath}.ops`, MAX_JSON_ARRAY_ITEMS).map((item, index) => decodePatchOp(item, `${innerPath}.ops[${index}]`))
    return { Patch: { key: decodeListKey(inner.key, `${innerPath}.key`), ops } }
  }
  if (tag === 'Replace') {
    const inner = readRecord(record.Replace, innerPath, ['key', 'html'])
    return { Replace: { key: decodeListKey(inner.key, `${innerPath}.key`), html: readString(inner.html, `${innerPath}.html`, MAX_HTML_BYTES, true) } }
  }
  if (tag === 'InsertBefore') {
    const inner = readRecord(record.InsertBefore, innerPath, ['before_key', 'key', 'html'], ['key', 'html'])
    return {
      InsertBefore: {
        before_key: decodeOptionalListKey(inner.before_key, `${innerPath}.before_key`),
        key: decodeListKey(inner.key, `${innerPath}.key`),
        html: readString(inner.html, `${innerPath}.html`, MAX_HTML_BYTES, true),
      },
    }
  }
  const inner = readRecord(record.MoveBefore, innerPath, ['before_key', 'key'], ['key'])
  return {
    MoveBefore: {
      before_key: decodeOptionalListKey(inner.before_key, `${innerPath}.before_key`),
      key: decodeListKey(inner.key, `${innerPath}.key`),
    },
  }
}

function decodePatchOp(value: unknown, path: string): WirePatchOp {
  const record = readRecord(value, path, ['SetText', 'SetAttr', 'RemoveAttr', 'SetBoolProp', 'ReplaceBlock', 'PatchChild', 'KeyedList', 'RegionPatch', 'RegionInsert', 'RegionRemove', 'RegionMove', 'FullSync'], [])
  const keys = Object.keys(record)
  if (keys.length !== 1) invalid(path, 'must be a single-variant PatchOp')
  const tag = keys[0]
  const innerPath = `${path}.${tag}`
  if (tag === 'SetText') {
    const inner = readRecord(record.SetText, innerPath, ['slot', 'text'])
    return {
      SetText: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        text: readString(inner.text, `${innerPath}.text`, MAX_JSON_STRING_BYTES, true),
      },
    }
  }
  if (tag === 'SetAttr') {
    const inner = readRecord(record.SetAttr, innerPath, ['slot', 'name', 'value', 'force'], ['slot', 'name', 'value'])
    return {
      SetAttr: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        name: readString(inner.name, `${innerPath}.name`, MAX_WIRE_FIELD_BYTES),
        value: readString(inner.value, `${innerPath}.value`, MAX_JSON_STRING_BYTES, true),
        force: hasOwn(inner, 'force') ? readBoolean(inner.force, `${innerPath}.force`) : false,
      },
    }
  }
  if (tag === 'RemoveAttr') {
    const inner = readRecord(record.RemoveAttr, innerPath, ['slot', 'name'])
    return {
      RemoveAttr: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        name: readString(inner.name, `${innerPath}.name`, MAX_WIRE_FIELD_BYTES),
      },
    }
  }
  if (tag === 'SetBoolProp') {
    const inner = readRecord(record.SetBoolProp, innerPath, ['slot', 'name', 'enabled'])
    return {
      SetBoolProp: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        name: readString(inner.name, `${innerPath}.name`, MAX_WIRE_FIELD_BYTES),
        enabled: readBoolean(inner.enabled, `${innerPath}.enabled`),
      },
    }
  }
  if (tag === 'ReplaceBlock') {
    const inner = readRecord(record.ReplaceBlock, innerPath, ['slot', 'html'])
    return {
      ReplaceBlock: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        html: readString(inner.html, `${innerPath}.html`, MAX_HTML_BYTES, true),
      },
    }
  }
  if (tag === 'PatchChild') {
    const inner = readRecord(record.PatchChild, innerPath, ['slot', 'ops'])
    const ops = readArray(inner.ops, `${innerPath}.ops`, MAX_JSON_ARRAY_ITEMS).map((item, index) => decodePatchOp(item, `${innerPath}.ops[${index}]`))
    return {
      PatchChild: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        ops,
      },
    }
  }
  if (tag === 'KeyedList') {
    const inner = readRecord(record.KeyedList, innerPath, ['slot', 'ops'])
    const ops = readArray(inner.ops, `${innerPath}.ops`, MAX_JSON_ARRAY_ITEMS).map((item, index) => decodeKeyedPatchOp(item, `${innerPath}.ops[${index}]`))
    return {
      KeyedList: {
        slot: readSafeInteger(inner.slot, `${innerPath}.slot`, MAX_U32),
        ops,
      },
    }
  }
  if (tag === 'RegionPatch') {
    const inner = readRecord(record.RegionPatch, innerPath, ['target', 'html'])
    return {
      RegionPatch: {
        target: readString(inner.target, `${innerPath}.target`, MAX_WIRE_FIELD_BYTES),
        html: readString(inner.html, `${innerPath}.html`, MAX_HTML_BYTES, true),
      },
    }
  }
  if (tag === 'RegionInsert') {
    const inner = readRecord(record.RegionInsert, innerPath, ['parent', 'before', 'html'], ['parent', 'html'])
    return {
      RegionInsert: {
        parent: readString(inner.parent, `${innerPath}.parent`, MAX_WIRE_FIELD_BYTES),
        before: inner.before == null ? null : readString(inner.before, `${innerPath}.before`, MAX_WIRE_FIELD_BYTES),
        html: readString(inner.html, `${innerPath}.html`, MAX_HTML_BYTES, true),
      },
    }
  }
  if (tag === 'RegionRemove') {
    const inner = readRecord(record.RegionRemove, innerPath, ['target'])
    return {
      RegionRemove: {
        target: readString(inner.target, `${innerPath}.target`, MAX_WIRE_FIELD_BYTES),
      },
    }
  }
  if (tag === 'RegionMove') {
    const inner = readRecord(record.RegionMove, innerPath, ['parent', 'target', 'before'], ['parent', 'target'])
    return {
      RegionMove: {
        parent: readString(inner.parent, `${innerPath}.parent`, MAX_WIRE_FIELD_BYTES),
        target: readString(inner.target, `${innerPath}.target`, MAX_WIRE_FIELD_BYTES),
        before: inner.before == null ? null : readString(inner.before, `${innerPath}.before`, MAX_WIRE_FIELD_BYTES),
      },
    }
  }
  const inner = readRecord(record.FullSync, innerPath, ['html'])
  return {
    FullSync: {
      html: readString(inner.html, `${innerPath}.html`, MAX_HTML_BYTES, true),
    },
  }
}
