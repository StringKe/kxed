export const FIELD_SELECT = '$field.select'
export const FIELD_TOGGLE = '$field.toggle'
export const FIELD_DATE = '$field.date'

export const OPTIMISTIC_ACTIONS = new Set([FIELD_SELECT, FIELD_TOGGLE, FIELD_DATE])

// 与服务端 store 的同名动作同一算法（toggle 见 collection.rs，date 见 date.rs 的 pick）：浏览器先算出新值，回执 morph 回来的值才是最终结论。算不出来（参数缺失、当前值形状不认识）时返回 null，照原样只发命令。
export function nextFieldValue(method: string, current: unknown, params: readonly unknown[]): { value: unknown } | null {
  const picked = params[1]
  if (picked === undefined) return null
  if (method === FIELD_SELECT) return { value: picked }
  if (method === FIELD_TOGGLE) {
    const items = currentItems(current)
    if (!items) return null
    const key = String(picked as string | number | boolean)
    const kept = items.filter((item) => String(item) !== key)
    if (kept.length !== items.length) return { value: kept }
    const exclusive = new Set(Array.isArray(params[2]) ? params[2].map(String) : [])
    return { value: exclusive.has(key) ? [picked] : [...items.filter((item) => !exclusive.has(String(item))), picked] }
  }
  if (method === FIELD_DATE && typeof picked === 'string') return { value: `${picked}T${timeOf(current) ?? fallbackClock(params[2]) ?? '00:00'}` }
  return null
}

// 与服务端 TemporalKind::display_text 同形：日期时间的 `T` 换成空格，其余按值原样显示。
export function temporalDisplayText(value: string) {
  return value.replace('T', ' ')
}

function currentItems(current: unknown): unknown[] | null {
  if (current == null || current === '') return []
  if (Array.isArray(current)) return current
  return typeof current === 'string' || typeof current === 'number' || typeof current === 'boolean' ? [current] : null
}

const isClock = (time: string) => time.length >= 5 && time[2] === ':'

function timeOf(value: unknown) {
  if (typeof value !== 'string') return null
  const time = value.includes('T') ? value.slice(value.indexOf('T') + 1) : ''
  return isClock(time) ? time : null
}

function fallbackClock(value: unknown) {
  return typeof value === 'string' && isClock(value) ? value : null
}

// 选项在新值里：select 与新值相等，toggle 在数组里，date 只比日期部分。
export function selectedIn(method: string, value: unknown, own: unknown) {
  if (method === FIELD_TOGGLE) return Array.isArray(value) && value.some((item) => String(item) === String(own))
  if (method === FIELD_DATE) return typeof value === 'string' && value.split('T')[0] === String(own)
  return sameValue(value, own)
}

export function sameValue(left: unknown, right: unknown) {
  const scalar = (value: unknown) => typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean'
  return scalar(left) && scalar(right) ? String(left) === String(right) : JSON.stringify(left) === JSON.stringify(right)
}
