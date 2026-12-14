export type RoundingMode = 'half-even' | 'half-up' | 'floor' | 'ceil' | 'trunc'

export interface CurrencyFormatOptions {
  locale?: string
  symbol?: string
  showCode?: boolean
  showSign?: boolean
  trimTrailingZeros?: boolean
}

const DEFAULT_CURRENCY = 'USD'
const DEFAULT_DECIMALS = 2
const MAX_DECIMALS = 18

const CURRENCY_SYMBOLS: Record<string, string> = {
  USD: '$',
  EUR: '€',
  GBP: '£',
  JPY: '¥',
  CNY: '¥',
  KRW: '₩',
  INR: '₹',
  BRL: 'R$',
  RUB: '₽',
  TRY: '₺',
  VND: '₫',
  THB: '฿',
  PHP: '₱',
}

function normalizeCurrency(currency: string): string {
  const code = currency.trim().toUpperCase()
  if (!/^[A-Z0-9_-]{2,12}$/.test(code)) {
    throw new RangeError(`invalid currency code: ${currency}`)
  }
  return code
}

function normalizeDecimals(decimals: number): number {
  if (!Number.isInteger(decimals) || decimals < 0 || decimals > MAX_DECIMALS) {
    throw new RangeError(`decimals must be an integer in 0..${MAX_DECIMALS}: ${decimals}`)
  }
  return decimals
}

function toSafeBigInt(value: bigint | number | string): bigint {
  if (typeof value === 'bigint') return value
  if (typeof value === 'number') {
    if (!Number.isSafeInteger(value)) {
      throw new RangeError(`number must be a safe integer: ${value}`)
    }
    return BigInt(value)
  }
  const trimmed = value.trim()
  if (!/^[+-]?\d+$/.test(trimmed)) {
    throw new RangeError(`invalid integer string: ${value}`)
  }
  return BigInt(trimmed)
}

function divideRounded(numerator: bigint, denominator: bigint, mode: RoundingMode): bigint {
  if (denominator === 0n) {
    throw new RangeError('division by zero')
  }
  const neg = (numerator < 0n) !== (denominator < 0n)
  const absNum = numerator < 0n ? -numerator : numerator
  const absDen = denominator < 0n ? -denominator : denominator
  const quot = absNum / absDen
  const rem = absNum % absDen
  if (rem === 0n) return neg ? -quot : quot

  const twiceRem = rem * 2n
  let inc = false
  if (mode === 'half-up') {
    inc = twiceRem >= absDen
  } else if (mode === 'half-even') {
    inc = twiceRem > absDen || (twiceRem === absDen && quot % 2n === 1n)
  } else if (mode === 'ceil') {
    inc = !neg
  } else if (mode === 'floor') {
    inc = neg
  }

  const magnitude = inc ? quot + 1n : quot
  return neg ? -magnitude : magnitude
}

function resolveSeparators(locale: string): { group: string; decimal: string } {
  try {
    const parts = new Intl.NumberFormat(locale).formatToParts(12345.6)
    const group = parts.find((p) => p.type === 'group')?.value ?? ','
    const decimal = parts.find((p) => p.type === 'decimal')?.value ?? '.'
    return { group, decimal }
  } catch {
    return { group: ',', decimal: '.' }
  }
}

function groupDigits(digits: string, separator: string): string {
  if (!separator || digits.length <= 3) return digits
  const chunks: string[] = []
  for (let end = digits.length; end > 0; end -= 3) {
    chunks.push(digits.slice(Math.max(0, end - 3), end))
  }
  return chunks.reverse().join(separator)
}

/** 整数最小单位不可变金额值对象：全程 bigint 运算，零浮点误差。 */
export class Money {
  readonly amount: bigint
  readonly currency: string
  readonly decimals: number

  private constructor(amount: bigint, currency: string, decimals: number) {
    this.amount = amount
    this.currency = normalizeCurrency(currency)
    this.decimals = normalizeDecimals(decimals)
  }

  static fromMinor(
    amount: bigint | number | string,
    currency = DEFAULT_CURRENCY,
    decimals = DEFAULT_DECIMALS,
  ): Money {
    return new Money(toSafeBigInt(amount), currency, decimals)
  }

  static fromWire(
    wire: string,
    currency = DEFAULT_CURRENCY,
    decimals = DEFAULT_DECIMALS,
  ): Money {
    return Money.fromMinor(wire, currency, decimals)
  }

  static fromMajor(
    value: string,
    currency = DEFAULT_CURRENCY,
    decimals = DEFAULT_DECIMALS,
  ): Money {
    const normalizedDecimals = normalizeDecimals(decimals)
    const trimmed = value.trim()
    const match = /^([+-]?)(\d+)(?:\.(\d+))?$/.exec(trimmed)
    if (!match) {
      throw new RangeError(`invalid decimal amount: ${value}`)
    }
    const sign = match[1] === '-' ? -1n : 1n
    const intPart = match[2] ?? '0'
    const fracPart = match[3] ?? ''
    if (fracPart.length > normalizedDecimals) {
      throw new RangeError(`fractional digits exceed decimals (${normalizedDecimals}): ${value}`)
    }
    const paddedFrac = fracPart.padEnd(normalizedDecimals, '0')
    const minor = BigInt(`${intPart}${paddedFrac}`) * sign
    return new Money(minor, currency, normalizedDecimals)
  }

  static zero(currency = DEFAULT_CURRENCY, decimals = DEFAULT_DECIMALS): Money {
    return new Money(0n, currency, decimals)
  }

  private assertCompatible(other: Money): void {
    if (this.currency !== other.currency || this.decimals !== other.decimals) {
      throw new Error(
        `currency mismatch: ${this.currency}(${this.decimals}) vs ${other.currency}(${other.decimals})`,
      )
    }
  }

  add(other: Money): Money {
    this.assertCompatible(other)
    return new Money(this.amount + other.amount, this.currency, this.decimals)
  }

  sub(other: Money): Money {
    this.assertCompatible(other)
    return new Money(this.amount - other.amount, this.currency, this.decimals)
  }

  negate(): Money {
    return new Money(-this.amount, this.currency, this.decimals)
  }

  abs(): Money {
    return this.amount < 0n ? this.negate() : this
  }

  mulInt(factor: bigint | number): Money {
    return new Money(this.amount * toSafeBigInt(factor), this.currency, this.decimals)
  }

  mulRatio(
    numerator: bigint | number,
    denominator: bigint | number,
    rounding: RoundingMode = 'half-even',
  ): Money {
    const num = toSafeBigInt(numerator)
    const den = toSafeBigInt(denominator)
    return new Money(divideRounded(this.amount * num, den, rounding), this.currency, this.decimals)
  }

  divInt(divisor: bigint | number, rounding: RoundingMode = 'half-even'): Money {
    return this.mulRatio(1n, divisor, rounding)
  }

  compare(other: Money): -1 | 0 | 1 {
    this.assertCompatible(other)
    if (this.amount < other.amount) return -1
    if (this.amount > other.amount) return 1
    return 0
  }

  equals(other: Money): boolean {
    return (
      this.currency === other.currency &&
      this.decimals === other.decimals &&
      this.amount === other.amount
    )
  }

  isZero(): boolean {
    return this.amount === 0n
  }

  isPositive(): boolean {
    return this.amount > 0n
  }

  isNegative(): boolean {
    return this.amount < 0n
  }

  toWireString(): string {
    return this.amount.toString(10)
  }

  toDecimalString(): string {
    const sign = this.amount < 0n ? '-' : ''
    const digits = (this.amount < 0n ? -this.amount : this.amount).toString(10)
    if (this.decimals === 0) return `${sign}${digits}`
    const padded = digits.padStart(this.decimals + 1, '0')
    const splitAt = padded.length - this.decimals
    return `${sign}${padded.slice(0, splitAt)}.${padded.slice(splitAt)}`
  }

  /** 按币种与本地化格式输出展示文本，支持任意大整数且无浮点精度损失。 */
  format(options: CurrencyFormatOptions = {}): string {
    const locale = options.locale ?? 'en-US'
    const { group, decimal } = resolveSeparators(locale)
    const sign = this.amount < 0n ? '-' : options.showSign && this.amount > 0n ? '+' : ''
    const digits = (this.amount < 0n ? -this.amount : this.amount).toString(10)

    let intDigits = digits
    let fracDigits = ''
    if (this.decimals > 0) {
      const padded = digits.padStart(this.decimals + 1, '0')
      const splitAt = padded.length - this.decimals
      intDigits = padded.slice(0, splitAt)
      fracDigits = padded.slice(splitAt)
      if (options.trimTrailingZeros) {
        fracDigits = fracDigits.replace(/0+$/, '')
      }
    }

    const formattedNumber = fracDigits
      ? `${groupDigits(intDigits, group)}${decimal}${fracDigits}`
      : groupDigits(intDigits, group)

    const symbol = options.symbol ?? CURRENCY_SYMBOLS[this.currency]
    const showCode = options.showCode ?? !symbol
    const prefix = symbol ? `${symbol}` : ''
    const suffix = showCode ? ` ${this.currency}` : ''
    return `${sign}${prefix}${formattedNumber}${suffix}`
  }

  toJSON(): string {
    return this.toWireString()
  }
}
