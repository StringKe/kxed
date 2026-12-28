// 客户端校验只判服务端同一套规则：判定逻辑与 sdui schema/validation/check.rs 逐条对应，不认识的规则名或参数不成立时放行，最终结论始终由服务端给出。
export interface ClientRule {
  rule: string
  value?: unknown
  message: string
}

export function parseRules(raw: string | undefined): ClientRule[] {
  if (!raw) return []
  try {
    const parsed: unknown = JSON.parse(raw)
    return Array.isArray(parsed) ? parsed.filter((item): item is ClientRule => Boolean(item) && typeof item.rule === 'string' && typeof item.message === 'string') : []
  } catch {
    return []
  }
}

// 空值只由 required 判定，其余规则遇空值通过；false 与 0 不算空，字符串按 trim 后判空。
export function failingMessage(rules: readonly ClientRule[], value: unknown): string | null {
  const empty = isEmpty(value)
  for (const rule of rules) {
    if (rule.rule === 'required') {
      if (empty) return rule.message
    } else if (!empty && !passes(rule, value)) return rule.message
  }
  return null
}

function isEmpty(value: unknown): boolean {
  if (value === undefined || value === null) return true
  if (typeof value === 'string') return value.trim() === ''
  if (Array.isArray(value)) return value.length === 0
  return typeof value === 'object' && Object.keys(value).length === 0
}

function passes(rule: ClientRule, value: unknown): boolean {
  const text = textOf(value)
  const limit = Number(rule.value)
  switch (rule.rule) {
    case 'min_length':
      return !Number.isFinite(limit) || lengthOf(value, text) >= limit
    case 'max_length':
      return !Number.isFinite(limit) || lengthOf(value, text) <= limit
    case 'min':
      return !Number.isFinite(limit) || ((n) => n !== undefined && n >= limit)(numberOf(value, text))
    case 'max':
      return !Number.isFinite(limit) || ((n) => n !== undefined && n <= limit)(numberOf(value, text))
    case 'pattern':
      return matchesPattern(String((rule.value as string | undefined) ?? ''), text)
    case 'email':
      return isEmail(text)
    case 'url':
      return isUrl(text)
    case 'integer':
      return typeof value === 'number' ? Number.isInteger(value) : /^[+-]?\d+$/.test(text.trim())
    case 'numeric':
      return numberOf(value, text) !== undefined
    case 'step':
      return matchesStep(rule.value, numberOf(value, text))
    case 'date_min':
      return typeof rule.value !== 'string' || rule.value === '' || text.trim() >= rule.value
    case 'date_max':
      return typeof rule.value !== 'string' || rule.value === '' || dateNotAfter(text.trim(), rule.value)
    case 'disabled_dates':
      return !Array.isArray(rule.value) || !rule.value.includes(text.trim().split('T')[0])
    default:
      return true
  }
}

function matchesStep(param: unknown, value: number | undefined): boolean {
  if (!param || typeof param !== 'object') return true
  const raw = param as { step?: unknown; base?: unknown; min?: unknown; max?: unknown }
  const step = Number(raw.step)
  const base = raw.base === undefined ? 0 : Number(raw.base)
  if (!Number.isFinite(step) || step <= 0 || !Number.isFinite(base)) return true
  if (value === undefined) return false
  if (raw.min !== undefined) {
    const min = Number(raw.min)
    if (Number.isFinite(min) && Math.abs(value - min) < 1e-9) return true
  }
  if (raw.max !== undefined) {
    const max = Number(raw.max)
    if (Number.isFinite(max) && Math.abs(value - max) < 1e-9) return true
  }
  const ratio = (value - base) / step
  return Math.abs(ratio - Math.round(ratio)) < 1e-9
}

function dateNotAfter(actual: string, ceiling: string): boolean {
  if (ceiling.length === 10 && actual.includes('T')) return actual.split('T')[0] <= ceiling
  return actual <= ceiling
}

function textOf(value: unknown): string {
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  return Array.isArray(value) ? value.join(',') : ''
}

// 长度按 Unicode 码点计，与服务端 chars().count() 一致。
function lengthOf(value: unknown, text: string): number {
  if (Array.isArray(value)) return value.length
  if (value && typeof value === 'object') return Object.keys(value).length
  return Array.from(text).length
}

const DECIMAL = /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/

function numberOf(value: unknown, text: string): number | undefined {
  if (typeof value === 'number') return Number.isFinite(value) ? value : undefined
  const trimmed = text.trim()
  return DECIMAL.test(trimmed) && Number.isFinite(Number(trimmed)) ? Number(trimmed) : undefined
}

const patterns = new Map<string, RegExp | null>()

function matchesPattern(source: string, text: string): boolean {
  if (!patterns.has(source)) {
    try {
      patterns.set(source, new RegExp('^(?:' + source + ')$', 'u'))
    } catch {
      patterns.set(source, null)
    }
  }
  const compiled = patterns.get(source)
  return compiled ? compiled.test(text) : true
}

function isEmail(text: string): boolean {
  const at = text.indexOf('@')
  if (at < 0) return false
  const local = text.slice(0, at)
  const domain = text.slice(at + 1)
  const shaped = (part: string) => part !== '' && !/\s/.test(part) && !part.includes('@')
  return shaped(local) && shaped(domain) && domain.includes('.') && domain.split('.').every((label) => label !== '' && !label.startsWith('-') && !label.endsWith('-'))
}

function isUrl(text: string): boolean {
  const split = text.indexOf('://')
  if (split < 0) return false
  const scheme = text.slice(0, split)
  const rest = text.slice(split + 3)
  const host = rest.split(/[/?#]/)[0]
  return /^[A-Za-z][A-Za-z0-9+.-]*$/.test(scheme) && host !== '' && !/\s/.test(rest)
}
