import { auditJsonFrame, hasOwn, LivecellResponseError, readArray, readBoolean, readRecord, readSafeInteger, readString, validateJsonPayload } from './json'
import { MAX_ASSETS, MAX_ASSET_KEY_BYTES, MAX_DISPATCHES, MAX_DISPATCH_PARAMS, MAX_EFFECTS, MAX_EFFECT_KIND_BYTES, MAX_HTML_BYTES, MAX_JSON_STRING_BYTES, MAX_RETURN_VALUES, MAX_URL_BYTES, MAX_WIRE_FIELD_BYTES } from './limits'
import type { WireAsset, WireAssetSource } from './wire'

export interface WireDispatch {
  name: string
  params: unknown[]
  self: boolean
}

export interface WireCommandError {
  code: string
  message: string
  operation_index: number
  target: string
  retry_after?: string
}

export type WireEffect =
  | { kind: 'morph'; target: string; html: string }
  | { kind: 'redirect'; url: string }
  | { kind: 'navigate'; url: string }
  | { kind: 'validation'; errors: unknown }
  | { kind: 'event'; name: string; payload: unknown }
  | { kind: 'remount'; reason: 'gone' | 'unavailable' }
  | { kind: string; payload: unknown }

export interface WireResponse {
  version: 1
  page: string
  connection?: string
  csrf?: string
  event_id?: string
  revision: number
  returns: unknown[]
  dispatches: WireDispatch[]
  error?: WireCommandError
  assets: WireAsset[]
  effects: WireEffect[]
}

const RESPONSE_KEYS = ['version', 'page', 'connection', 'csrf', 'event_id', 'revision', 'returns', 'dispatches', 'error', 'assets', 'effects'] as const
const EFFECT_KEYS = ['kind', 'target', 'html', 'url', 'errors', 'name', 'payload', 'reason'] as const
const REMOUNT_REASONS = new Set(['gone', 'unavailable'])

export function decodeWireResponse(value: unknown): WireResponse {
  auditJsonFrame(value)
  const response = readRecord(value, '$', RESPONSE_KEYS, ['version', 'page', 'revision', 'assets', 'effects'])
  if (response.version !== 1) invalid('$.version', 'must equal 1')
  const decoded: WireResponse = {
    version: 1,
    page: readString(response.page, '$.page', MAX_WIRE_FIELD_BYTES),
    revision: readSafeInteger(response.revision, '$.revision'),
    returns: decodePayloadArray(response, 'returns'),
    dispatches: decodeDispatches(response),
    assets: decodeAssets(response.assets),
    effects: decodeEffects(response.effects),
  }
  if (hasOwn(response, 'connection')) decoded.connection = readString(response.connection, '$.connection', MAX_WIRE_FIELD_BYTES)
  if (hasOwn(response, 'csrf')) decoded.csrf = readString(response.csrf, '$.csrf', MAX_WIRE_FIELD_BYTES)
  if (Boolean(decoded.connection) !== Boolean(decoded.csrf)) invalid('$', 'connection and csrf must be provided together')
  if (hasOwn(response, 'event_id')) decoded.event_id = readString(response.event_id, '$.event_id', MAX_WIRE_FIELD_BYTES)
  if (hasOwn(response, 'error')) decoded.error = decodeError(response.error)
  if (decoded.error && !decoded.event_id) invalid('$.error', 'requires event_id')
  return decoded
}

export function wireResponseEventId(value: unknown): string | undefined {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.getPrototypeOf(value) !== Object.prototype) return undefined
  const descriptor = Object.getOwnPropertyDescriptor(value, 'event_id')
  if (!descriptor || !descriptor.enumerable || !('value' in descriptor)) return undefined
  try {
    return readString(descriptor.value, '$.event_id', MAX_WIRE_FIELD_BYTES)
  } catch {
    return undefined
  }
}

function decodePayloadArray(response: Record<string, unknown>, key: string) {
  if (!hasOwn(response, key)) return []
  return readArray(response[key], `$.${key}`, MAX_RETURN_VALUES).map((item, index) => validateJsonPayload(item, `$.${key}[${index}]`))
}

function decodeDispatches(response: Record<string, unknown>) {
  if (!hasOwn(response, 'dispatches')) return []
  return readArray(response.dispatches, '$.dispatches', MAX_DISPATCHES).map((value, index) => {
    const path = `$.dispatches[${index}]`
    const dispatch = readRecord(value, path, ['name', 'params', 'self'])
    const params = readArray(dispatch.params, `${path}.params`, MAX_DISPATCH_PARAMS).map((param, paramIndex) => validateJsonPayload(param, `${path}.params[${paramIndex}]`))
    return { name: readString(dispatch.name, `${path}.name`, MAX_WIRE_FIELD_BYTES), params, self: readBoolean(dispatch.self, `${path}.self`) }
  })
}

const ERROR_KEYS = ['code', 'message', 'operation_index', 'target'] as const

function decodeError(value: unknown): WireCommandError {
  const error = readRecord(value, '$.error', [...ERROR_KEYS, 'retry_after'], ERROR_KEYS)
  const decoded: WireCommandError = {
    code: readString(error.code, '$.error.code', MAX_WIRE_FIELD_BYTES),
    message: readString(error.message, '$.error.message', MAX_JSON_STRING_BYTES, true),
    operation_index: readSafeInteger(error.operation_index, '$.error.operation_index', MAX_RETURN_VALUES),
    target: readString(error.target, '$.error.target', MAX_WIRE_FIELD_BYTES),
  }
  if (hasOwn(error, 'retry_after')) decoded.retry_after = readString(error.retry_after, '$.error.retry_after', MAX_WIRE_FIELD_BYTES)
  return decoded
}

function decodeEffects(value: unknown) {
  return readArray(value, '$.effects', MAX_EFFECTS).map((effect, index) => decodeEffect(effect, `$.effects[${index}]`))
}

function decodeEffect(value: unknown, path: string): WireEffect {
  const candidate = readRecord(value, path, EFFECT_KEYS, ['kind'])
  const kind = readString(candidate.kind, `${path}.kind`, MAX_EFFECT_KIND_BYTES)
  if (kind === 'morph') {
    const effect = readRecord(value, path, ['kind', 'target', 'html'])
    return { kind, target: readString(effect.target, `${path}.target`, MAX_WIRE_FIELD_BYTES), html: readString(effect.html, `${path}.html`, MAX_HTML_BYTES, true) }
  }
  if (kind === 'redirect') {
    const effect = readRecord(value, path, ['kind', 'url'])
    return { kind, url: readString(effect.url, `${path}.url`, MAX_URL_BYTES) }
  }
  if (kind === 'navigate') {
    const effect = readRecord(value, path, ['kind', 'url'])
    return { kind, url: readString(effect.url, `${path}.url`, MAX_URL_BYTES) }
  }
  if (kind === 'validation') {
    const effect = readRecord(value, path, ['kind', 'errors'])
    return { kind, errors: validateJsonPayload(effect.errors, `${path}.errors`) }
  }
  if (kind === 'event') {
    const effect = readRecord(value, path, ['kind', 'name', 'payload'])
    return { kind, name: readString(effect.name, `${path}.name`, MAX_WIRE_FIELD_BYTES), payload: validateJsonPayload(effect.payload, `${path}.payload`) }
  }
  if (kind === 'remount') {
    const effect = readRecord(value, path, ['kind', 'reason'])
    const reason = readString(effect.reason, `${path}.reason`, MAX_EFFECT_KIND_BYTES)
    if (!REMOUNT_REASONS.has(reason)) invalid(`${path}.reason`, 'must be gone or unavailable')
    return { kind, reason: reason as 'gone' | 'unavailable' }
  }
  const effect = readRecord(value, path, ['kind', 'payload'])
  return { kind, payload: validateJsonPayload(effect.payload, `${path}.payload`) }
}

function decodeAssets(value: unknown) {
  return readArray(value, '$.assets', MAX_ASSETS).map((asset, index) => decodeAsset(asset, `$.assets[${index}]`))
}

function decodeAsset(value: unknown, path: string): WireAsset {
  const candidate = readRecord(value, path, ['kind', 'key', 'source', 'defer', 'module', 'order'], ['kind', 'key', 'source'])
  const kind = readString(candidate.kind, `${path}.kind`, MAX_WIRE_FIELD_BYTES)
  const key = readString(candidate.key, `${path}.key`, MAX_ASSET_KEY_BYTES)
  const source = decodeAssetSource(candidate.source, `${path}.source`)
  if (kind === 'style') {
    readRecord(value, path, ['kind', 'key', 'source'])
    return { kind, key, source }
  }
  if (kind !== 'script') invalid(`${path}.kind`, 'must be style or script')
  const script = readRecord(value, path, ['kind', 'key', 'source', 'defer', 'module', 'order'])
  if (script.order !== 'before_alpine' && script.order !== 'alpine' && script.order !== 'application') invalid(`${path}.order`, 'must be a Livecell script order')
  return { kind, key, source, defer: readBoolean(script.defer, `${path}.defer`), module: readBoolean(script.module, `${path}.module`), order: script.order }
}

function decodeAssetSource(value: unknown, path: string): WireAssetSource {
  const candidate = readRecord(value, path, ['kind', 'url', 'content'], ['kind'])
  if (candidate.kind === 'inline') {
    const source = readRecord(value, path, ['kind', 'content'])
    return { kind: 'inline', content: readString(source.content, `${path}.content`, MAX_JSON_STRING_BYTES, true) }
  }
  if (candidate.kind === 'remote') {
    const source = readRecord(value, path, ['kind', 'url'])
    return { kind: 'remote', url: readString(source.url, `${path}.url`, MAX_URL_BYTES) }
  }
  if (candidate.kind === 'file') {
    const source = readRecord(value, path, ['kind', 'url'])
    const url = readString(source.url, `${path}.url`, MAX_URL_BYTES)
    if (!/^assets\/[0-9a-f]{16}\/.+/.test(url)) invalid(`${path}.url`, 'must be a content-addressed Livecell asset path')
    return { kind: 'file', url }
  }
  invalid(`${path}.kind`, 'must be file, inline or remote')
}

function invalid(path: string, reason: string): never {
  throw new LivecellResponseError(path, reason)
}
