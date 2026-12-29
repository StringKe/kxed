import { MAX_JSON_ARRAY_ITEMS, MAX_JSON_DEPTH, MAX_JSON_NODES, MAX_JSON_OBJECT_PROPERTIES, MAX_JSON_STRING_BYTES, MAX_RESPONSE_BYTES } from './limits'

type JsonRecord = Record<string, unknown>

/** 会改到原型链的键名：响应里出现即拒收，按键名写对象的代码也要跳过。 */
export const FORBIDDEN_KEYS: ReadonlySet<string> = new Set(['__proto__', 'constructor', 'prototype'])

interface AuditBudget {
  bytes: number
  deferredMaxBytes: number
  deferredStrings: string[]
  nodes: number
  seen: WeakSet<object>
}

export class LivecellResponseError extends Error {
  readonly path: string

  constructor(path: string, reason: string) {
    super(`Invalid Livecell response at ${path}: ${reason}`)
    this.path = path
    this.name = 'LivecellResponseError'
  }
}

export function auditJsonFrame(value: unknown) {
  audit(value, '$', 0, { bytes: 0, deferredMaxBytes: 0, deferredStrings: [], nodes: 0, seen: new WeakSet() })
}

export function readRecord(value: unknown, path: string, allowed: readonly string[], required: readonly string[] = allowed): JsonRecord {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.getPrototypeOf(value) !== Object.prototype) fail(path, 'must be a JSON object')
  const record = value as JsonRecord
  const keys = Object.keys(record)
  for (const key of keys) if (!allowed.includes(key)) fail(`${path}.${key}`, 'is not allowed')
  for (const key of required) if (!Object.prototype.hasOwnProperty.call(record, key)) fail(`${path}.${key}`, 'is required')
  return record
}

export function readArray(value: unknown, path: string, limit: number): unknown[] {
  if (!Array.isArray(value)) fail(path, 'must be an array')
  if (value.length > limit) fail(path, `exceeds ${limit} items`)
  return value
}

export function readString(value: unknown, path: string, limit: number, allowEmpty = false): string {
  if (typeof value !== 'string') fail(path, 'must be a string')
  if (!allowEmpty && value.length === 0) fail(path, 'must not be empty')
  if (utf8Bytes(value, limit) > limit) fail(path, `exceeds ${limit} UTF-8 bytes`)
  return value
}

export function readBoolean(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, 'must be a boolean')
  return value
}

export function readSafeInteger(value: unknown, path: string, maximum = Number.MAX_SAFE_INTEGER): number {
  if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0 || value > maximum) fail(path, `must be an integer from 0 through ${maximum}`)
  return value
}

export function validateJsonPayload(value: unknown, path: string): unknown {
  validateStrings(value, path)
  return value
}

export function hasOwn(record: JsonRecord, key: string) {
  return Object.prototype.hasOwnProperty.call(record, key)
}

function audit(value: unknown, path: string, depth: number, budget: AuditBudget) {
  budget.nodes += 1
  if (budget.nodes > MAX_JSON_NODES) fail('$', `exceeds ${MAX_JSON_NODES} JSON nodes`)
  if (depth > MAX_JSON_DEPTH) fail(path, `exceeds JSON depth ${MAX_JSON_DEPTH}`)
  if (value === null) return addBytes(budget, 4)
  if (typeof value === 'string') return addStringBytes(budget, value)
  if (typeof value === 'boolean') return addBytes(budget, value ? 4 : 5)
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) fail(path, 'must be a finite JSON number')
    return addBytes(budget, String(value).length)
  }
  if (typeof value !== 'object') fail(path, 'contains a non-JSON value')
  if (budget.seen.has(value)) fail(path, 'contains a repeated or cyclic object')
  budget.seen.add(value)
  if (Array.isArray(value)) return auditArray(value, path, depth, budget)
  return auditObject(value, path, depth, budget)
}

function auditArray(value: unknown[], path: string, depth: number, budget: AuditBudget) {
  if (Object.getPrototypeOf(value) !== Array.prototype || Object.getOwnPropertySymbols(value).length !== 0) fail(path, 'must be an ordinary JSON array')
  if (value.length > MAX_JSON_ARRAY_ITEMS) fail(path, `exceeds ${MAX_JSON_ARRAY_ITEMS} array items`)
  const names = Object.getOwnPropertyNames(value)
  if (names.length !== value.length + 1) fail(path, 'must be a dense JSON array without extra properties')
  for (const name of names) {
    if (name === 'length') continue
    const index = Number(name)
    const descriptor = Object.getOwnPropertyDescriptor(value, name)
    if (!Number.isInteger(index) || index < 0 || index >= value.length || String(index) !== name || !descriptor || !descriptor.enumerable || !('value' in descriptor)) fail(`${path}[${name}]`, 'must be an ordinary JSON array item')
  }
  addBytes(budget, value.length > 0 ? value.length + 1 : 2)
  for (let index = 0; index < value.length; index += 1) audit(value[index], `${path}[${index}]`, depth + 1, budget)
}

function auditObject(value: object, path: string, depth: number, budget: AuditBudget) {
  if (Object.getPrototypeOf(value) !== Object.prototype || Object.getOwnPropertySymbols(value).length !== 0) fail(path, 'must be an ordinary JSON object')
  const names = Object.getOwnPropertyNames(value)
  if (names.length > MAX_JSON_OBJECT_PROPERTIES) fail(path, `exceeds ${MAX_JSON_OBJECT_PROPERTIES} object properties`)
  addBytes(budget, names.length > 0 ? names.length + 1 : 2)
  for (const name of names) {
    if (FORBIDDEN_KEYS.has(name)) fail(`${path}.${name}`, 'uses a prototype pollution key')
    if (utf8Bytes(name, MAX_JSON_STRING_BYTES) > MAX_JSON_STRING_BYTES) fail(`${path}.${name}`, `exceeds ${MAX_JSON_STRING_BYTES} UTF-8 bytes`)
    const descriptor = Object.getOwnPropertyDescriptor(value, name)
    if (!descriptor || !descriptor.enumerable || !('value' in descriptor)) fail(`${path}.${name}`, 'must be an ordinary JSON property')
    addStringBytes(budget, name)
    addBytes(budget, 1)
    audit(descriptor.value, `${path}.${name}`, depth + 1, budget)
  }
}

function validateStrings(value: unknown, path: string) {
  if (typeof value === 'string') {
    if (utf8Bytes(value, MAX_JSON_STRING_BYTES) > MAX_JSON_STRING_BYTES) fail(path, `exceeds ${MAX_JSON_STRING_BYTES} UTF-8 bytes`)
    return
  }
  if (!value || typeof value !== 'object') return
  if (Array.isArray(value)) {
    for (let index = 0; index < value.length; index += 1) validateStrings(value[index], `${path}[${index}]`)
    return
  }
  for (const key of Object.keys(value)) validateStrings((value as JsonRecord)[key], `${path}.${key}`)
}

function jsonStringBytes(value: string, budget: AuditBudget) {
  let bytes = 2
  const length = value.length
  const checkEach = budget.bytes + length * 6 + 2 > MAX_RESPONSE_BYTES
  for (let index = 0; index < length; index += 1) {
    const unit = value.charCodeAt(index)
    if (unit < 128) {
      if (unit === 34 || unit === 92 || unit === 8 || unit === 9 || unit === 10 || unit === 12 || unit === 13) bytes += 2
      else if (unit < 32) bytes += 6
      else bytes += 1
    } else if (unit < 2048) bytes += 2
    else if (unit >= 0xd800 && unit <= 0xdfff) {
      if (unit <= 0xdbff && index + 1 < length && value.charCodeAt(index + 1) >= 0xdc00 && value.charCodeAt(index + 1) <= 0xdfff) {
        bytes += 4
        index += 1
      } else bytes += 6
    } else bytes += 3
    if (checkEach && budget.bytes + bytes > MAX_RESPONSE_BYTES) fail('$', `exceeds ${MAX_RESPONSE_BYTES} encoded bytes`)
  }
  return bytes
}

// 数到超过 maximum 即停；不传 maximum 时给出完整的 UTF-8 字节数。
export function utf8Bytes(value: string, maximum = Infinity) {
  if (maximum !== Infinity && value.length * 3 <= maximum) return value.length
  let bytes = 0
  for (let index = 0; index < value.length && bytes <= maximum; index += 1) {
    const unit = value.charCodeAt(index)
    if (unit < 128) bytes += 1
    else if (unit < 2048) bytes += 2
    else if (unit >= 0xd800 && unit <= 0xdbff && index + 1 < value.length && value.charCodeAt(index + 1) >= 0xdc00 && value.charCodeAt(index + 1) <= 0xdfff) {
      bytes += 4
      index += 1
    } else bytes += 3
  }
  return bytes
}

function flushDeferredStrings(budget: AuditBudget) {
  if (budget.deferredStrings.length === 0) return
  const pending = budget.deferredStrings.splice(0)
  budget.deferredMaxBytes = 0
  for (let index = 0; index < pending.length; index += 1) {
    budget.bytes += jsonStringBytes(pending[index], budget)
    if (budget.bytes > MAX_RESPONSE_BYTES) fail('$', `exceeds ${MAX_RESPONSE_BYTES} encoded bytes`)
  }
}

function addStringBytes(budget: AuditBudget, value: string) {
  const worstCase = value.length * 6 + 2
  if (budget.bytes + budget.deferredMaxBytes + worstCase <= MAX_RESPONSE_BYTES) {
    budget.deferredMaxBytes += worstCase
    budget.deferredStrings.push(value)
    return
  }
  flushDeferredStrings(budget)
  addBytes(budget, jsonStringBytes(value, budget))
}

function addBytes(budget: AuditBudget, bytes: number) {
  budget.bytes += bytes
  if (budget.bytes + budget.deferredMaxBytes > MAX_RESPONSE_BYTES) flushDeferredStrings(budget)
  if (budget.bytes > MAX_RESPONSE_BYTES) fail('$', `exceeds ${MAX_RESPONSE_BYTES} encoded bytes`)
}

function fail(path: string, reason: string): never {
  throw new LivecellResponseError(path, reason)
}
