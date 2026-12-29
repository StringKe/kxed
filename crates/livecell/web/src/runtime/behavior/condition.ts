// Rust 端 `Condition` 写进 `data-kxed-when` 的条件树。取值规则与 `sdui/schema/condition` 相同，两侧的用例都读 tests/fixtures/condition-cases.json，改规则先改那份样例。
// `eq` 的第四项只在期望值是数字时出现，按数值再比一次。
export type Condition = [op: 'eq', path: string, flag: boolean] | [op: 'eq', path: string, text: string, number?: number] | [op: 'filled' | 'checked', path: string] | [op: '>' | '>=' | '<' | '<=', path: string, bound: number] | [op: 'and' | 'or', nodes: Condition[]] | [op: 'not', node: Condition]

// Rust `f64` 接受的有限十进制写法，不含 `0x10` 这类 `Number()` 才认的写法。
const DECIMAL = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i
const TRUE_WORDS = ['true', 'on', 'yes']

export function holds(node: Condition, get: (path: string) => unknown): boolean {
  switch (node[0]) {
    case 'and':
      return node[1].every((child) => holds(child, get))
    case 'or':
      return node[1].some((child) => holds(child, get))
    case 'not':
      return !holds(node[1], get)
    case 'filled':
      return filled(get(node[1]))
    case 'checked':
      return checked(get(node[1]))
    case 'eq': {
      const value = get(node[1])
      if (typeof node[2] === 'boolean') return value !== undefined && checked(value) === node[2]
      return text(value) === node[2] || (node[3] !== undefined && decimal(value) === node[3])
    }
    case '>':
      return decimal(get(node[1])) > node[2]
    case '>=':
      return decimal(get(node[1])) >= node[2]
    case '<':
      return decimal(get(node[1])) < node[2]
    case '<=':
      return decimal(get(node[1])) <= node[2]
  }
}

function filled(value: unknown): boolean {
  if (value === null || value === undefined) return false
  if (typeof value === 'string') return trim(value) !== ''
  return typeof value !== 'object' || Object.keys(value).length > 0
}

function checked(value: unknown): boolean {
  if (typeof value === 'boolean') return value
  if (typeof value === 'string' && TRUE_WORDS.includes(trim(value).toLowerCase())) return true
  const number = decimal(value)
  return !Number.isNaN(number) && number !== 0
}

// 不是数字时返回 NaN，它与任何数比较都不成立。
function decimal(value: unknown): number {
  const number = typeof value === 'string' && DECIMAL.test(trim(value)) ? Number(trim(value)) : value
  return typeof number === 'number' && Number.isFinite(number) ? number : NaN
}

function text(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (Array.isArray(value)) return value.map(text).filter(Boolean).join(', ')
  return typeof value === 'string' ? value : JSON.stringify(value)
}

// `String.prototype.trim` 去掉 U+FEFF、留下 U+0085，与 Rust 的 `trim` 正好相反，所以按 Unicode 的 White_Space 自己去。
function trim(value: string): string {
  return /\P{White_Space}(?:.*\P{White_Space})?/su.exec(value)?.[0] ?? ''
}
