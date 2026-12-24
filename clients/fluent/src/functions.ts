import { FluentNumber, FluentType, type FluentFunction, type FluentValue } from '@fluent/bundle'

/** Intl 缺省只留 3 位小数，服务端保留最短十进制写法，这里放宽到 Intl 各实现都接受的上限。 */
const MAX_FRACTION_DIGITS = 20

type DateLength = 'short' | 'medium' | 'long'
type FluentScope = Parameters<FluentType<unknown>['toString']>[0]

export type NumberingSystem = 'latn'

export function fluentNumber(value: number, numberingSystem?: NumberingSystem): FluentNumber {
  return new FluentNumber(value, {
    maximumFractionDigits: MAX_FRACTION_DIGITS,
    ...(numberingSystem ? { numberingSystem } : {}),
  })
}

function textOption(value: FluentValue | undefined): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function digitsOption(value: FluentValue | undefined): number | undefined {
  return value instanceof FluentNumber ? Math.min(Math.max(Math.trunc(value.value), 0), MAX_FRACTION_DIGITS) : undefined
}

/** 选项与 `kxed-i18n` 的 `NUMBER` 一致：分组、小数位、`style: "currency"` 与 `type: "ordinal"`。 */
export const NUMBER: FluentFunction = (positional, named) => {
  const input = positional[0]
  if (!(input instanceof FluentNumber)) {
    throw new TypeError('NUMBER() takes a number argument')
  }

  const options: Intl.NumberFormatOptions & { type?: Intl.PluralRuleType } = { ...input.opts }
  if (textOption(named.useGrouping) === 'false') options.useGrouping = false
  if (textOption(named.type) === 'ordinal') options.type = 'ordinal'

  if (textOption(named.style) === 'currency') {
    const currency = textOption(named.currency)
    if (!currency || !/^[a-z]{3}$/i.test(currency)) {
      throw new RangeError('NUMBER() with style: "currency" takes an ISO 4217 currency code')
    }
    // 金额的小数位只由币种决定。
    delete options.minimumFractionDigits
    delete options.maximumFractionDigits
    options.style = 'currency'
    options.currency = currency.toUpperCase()
    return new FluentNumber(input.value, options)
  }

  const minimum = digitsOption(named.minimumFractionDigits)
  const maximum = digitsOption(named.maximumFractionDigits)
  if (minimum !== undefined) options.minimumFractionDigits = minimum
  if (maximum !== undefined) options.maximumFractionDigits = maximum
  if ((options.minimumFractionDigits ?? 0) > (options.maximumFractionDigits ?? MAX_FRACTION_DIGITS)) {
    options.maximumFractionDigits = options.minimumFractionDigits
  }
  return new FluentNumber(input.value, options)
}

const ISO_DATE_TIME =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:[.,]\d+)?)?(?:Z|[+-]\d{2}(?::?\d{2})?)?(?:\[[^\]]+\])*)?$/i

interface WallClock {
  readonly epochMs: number
  readonly hasTime: boolean
}

/** 按字面时刻读取，时差只校验格式不换算，与服务端一致。 */
function parseWallClock(text: string): WallClock | undefined {
  const match = ISO_DATE_TIME.exec(text.trim())
  if (!match) return undefined
  const [year, month, day, hour, minute, second] = match.slice(1, 7).map((part) => Number(part ?? 0)) as [
    number, number, number, number, number, number,
  ]
  if (hour > 23 || minute > 59 || second > 59) return undefined
  const date = new Date(0)
  date.setUTCFullYear(year, month - 1, day)
  date.setUTCHours(hour, minute, second)
  // Date 会把 2 月 30 日顺延到 3 月，读回来不一致就是无效日期。
  if (date.getUTCMonth() !== month - 1 || date.getUTCDate() !== day) return undefined
  return { epochMs: date.getTime(), hasTime: match[4] !== undefined }
}

class FluentWallClock extends FluentType<string> {
  constructor(
    text: string,
    private readonly moment: WallClock,
    private readonly length: DateLength,
    private readonly numberingSystem?: NumberingSystem,
  ) {
    super(text)
  }

  override toString(scope?: FluentScope): string {
    if (!scope) return this.value
    const formatter = scope.memoizeIntlObject(Intl.DateTimeFormat, {
      dateStyle: this.length,
      ...(this.moment.hasTime ? { timeStyle: 'medium' as const } : {}),
      timeZone: 'UTC',
      ...(this.numberingSystem ? { numberingSystem: this.numberingSystem } : {}),
    })
    return formatter.format(this.moment.epochMs)
  }
}

/** 参数是 RFC 3339 或 ISO 8601 文本，`dateStyle` 取 `short`、`medium`（缺省）、`long`，`full` 按 `long`。 */
export const createDatetime = (numberingSystem?: NumberingSystem): FluentFunction => (positional, named) => {
  const text = positional[0]
  const moment = typeof text === 'string' ? parseWallClock(text) : undefined
  if (typeof text !== 'string' || !moment) {
    throw new TypeError('DATETIME() takes an RFC 3339 or ISO 8601 text argument')
  }
  const style = textOption(named.dateStyle)
  const length: DateLength = style === 'short' ? 'short' : style === 'long' || style === 'full' ? 'long' : 'medium'
  return new FluentWallClock(text, moment, length, numberingSystem)
}
