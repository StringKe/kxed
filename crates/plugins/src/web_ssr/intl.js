(native) => {
  const base = Object.getPrototypeOf(Intl).DateTimeFormat
  const tags = (locales) => {
    if (locales === undefined) return []
    const list = typeof locales === 'string' ? [locales] : Array.from(locales)
    return [...new Set(list.map((tag) => {
      const canonical = native.canonical(String(tag))
      if (canonical === undefined) throw new RangeError(`Incorrect locale information provided: ${tag}`)
      return canonical
    }))]
  }
  const digits = (options, name) => {
    const value = options[name]
    if (value === undefined) return undefined
    const number = Math.floor(Number(value))
    if (!(number >= 0 && number <= 100)) throw new RangeError(`${name} value is out of range`)
    return number
  }
  const fraction = (options) => {
    let min = digits(options, 'minimumFractionDigits')
    let max = digits(options, 'maximumFractionDigits')
    if (min !== undefined && max !== undefined && min > max) {
      throw new RangeError('maximumFractionDigits value is out of range')
    }
    min ??= 0
    max ??= Math.max(min, 3)
    return { min: Math.min(min, max), max }
  }
  const UNSUPPORTED = [
    'notation', 'compactDisplay', 'unit', 'unitDisplay', 'currencyDisplay', 'currencySign', 'signDisplay',
    'minimumIntegerDigits', 'minimumSignificantDigits', 'maximumSignificantDigits',
    'roundingIncrement', 'roundingMode', 'roundingPriority', 'trailingZeroDisplay',
  ]
  // 沙箱没有实现的选项直接报错，不悄悄输出和浏览器不同的文字。
  const reject = (options, names) => {
    for (const name of names) {
      if (options[name] !== undefined) {
        throw new RangeError(`Intl.NumberFormat option '${name}' is not available during SSR`)
      }
    }
  }
  // 只支持固定成 0-9；不给时用语言自己的数字。
  const latinDigits = ({ numberingSystem }) => {
    if (numberingSystem === undefined || numberingSystem === 'latn') return numberingSystem === 'latn'
    throw new RangeError(`Intl numberingSystem '${numberingSystem}' is not available during SSR`)
  }
  // 已被页面脚本换成自己实现的成员保持不动。
  const define = (name, value) => {
    if (Object.getOwnPropertyDescriptor(Intl, name)?.get) {
      Object.defineProperty(Intl, name, { value, writable: true, configurable: true })
    }
  }

  class NumberFormat {
    #locale
    #options
    constructor(locales, options = {}) {
      reject(options, UNSUPPORTED)
      const latin = latinDigits(options)
      const { style = 'decimal', currency } = options
      const grouping = options.useGrouping !== false && options.useGrouping !== 'false'
      this.#locale = tags(locales)[0] ?? 'en'
      if (style === 'currency') {
        if (typeof currency !== 'string') throw new TypeError('Currency code is required with currency style.')
        if (!/^[a-z]{3}$/i.test(currency)) throw new RangeError(`Invalid currency code : ${currency}`)
        reject(options, ['minimumFractionDigits', 'maximumFractionDigits'])
        this.#options = { style, currency: currency.toUpperCase() }
      } else if (style === 'decimal') {
        const { min, max } = fraction(options)
        this.#options = { style, minimumFractionDigits: min, maximumFractionDigits: max, useGrouping: grouping }
      } else {
        throw new RangeError(`Intl.NumberFormat style '${style}' is not available during SSR`)
      }
      this.format = (value) => {
        const o = this.#options
        return o.style === 'currency'
          ? native.currency(this.#locale, Number(value), o.currency, latin)
          : native.number(
              this.#locale, Number(value), o.minimumFractionDigits, o.maximumFractionDigits, o.useGrouping, latin,
            )
      }
    }
    resolvedOptions() {
      return { locale: this.#locale, numberingSystem: 'latn', ...this.#options }
    }
    static supportedLocalesOf(locales) {
      return tags(locales)
    }
  }

  class PluralRules {
    #locale
    #type
    #digits
    constructor(locales, options = {}) {
      const { type = 'cardinal' } = options
      if (type !== 'cardinal' && type !== 'ordinal') {
        throw new RangeError(`Value ${type} out of range for Intl.PluralRules options property type`)
      }
      this.#locale = tags(locales)[0] ?? 'en'
      this.#type = type
      this.#digits = fraction(options)
    }
    select(value) {
      const { min, max } = this.#digits
      return native.plural(this.#locale, Number(value), min, max, this.#type === 'ordinal')
    }
    resolvedOptions() {
      const { min, max } = this.#digits
      return { locale: this.#locale, type: this.#type, minimumFractionDigits: min, maximumFractionDigits: max }
    }
    static supportedLocalesOf(locales) {
      return tags(locales)
    }
  }

  // 底层实现不认构造参数里的 dateStyle；UTC 下的 short、medium、long 改由服务端同一份 CLDR 数据输出，其余写法照旧。
  class DateTimeFormat extends base {
    #styled
    constructor(locales, options = {}) {
      super(locales, options)
      const { dateStyle, timeStyle, timeZone } = options
      const utc = typeof timeZone === 'string' && timeZone.toUpperCase() === 'UTC'
      const styled = ['short', 'medium', 'long'].includes(dateStyle) && (timeStyle === undefined || timeStyle === 'medium')
      if (utc && styled) {
        const latin = latinDigits(options)
        this.#styled = { locale: tags(locales)[0] ?? 'en', dateStyle, time: timeStyle !== undefined, latin }
      }
    }
    format(date) {
      if (!this.#styled) return super.format(date)
      const { locale, dateStyle, time, latin } = this.#styled
      const iso = new Date(date === undefined ? Date.now() : date).toISOString()
      return native.date(locale, time ? iso : iso.split('T')[0], dateStyle, latin)
    }
  }

  define('getCanonicalLocales', (locales) => tags(locales))
  define('NumberFormat', NumberFormat)
  define('PluralRules', PluralRules)
  define('DateTimeFormat', DateTimeFormat)
}
