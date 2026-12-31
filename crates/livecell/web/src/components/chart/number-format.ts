import type { KxedChartNumberFormat, KxedChartPayload } from '#runtime/behavior/contract'

type Fields = Record<string, unknown>

// 数据标签缺省显示数值的图表类型；其余类型缺省显示名称。
const VALUE_LABELS = new Set(['bar', 'line', 'heatmap', 'scatter'])

const SHORTEST = new Intl.NumberFormat('en-US', { maximumFractionDigits: 20, useGrouping: false })

// 服务端恰好在一半时舍到偶数，toFixed 总是进位；同一个数在提示与数据表里要写成一样。
function fixed(value: number, digits: number) {
  const text = value.toFixed(digits)
  if ((value * 2 ** (digits + 1)) % 2 !== 1) return text
  const down = value.toFixed(digits + 1).slice(0, digits === 0 ? -2 : -1)
  return Number(down.at(-1)) % 2 === 0 ? down : text
}

/** 与服务端 `ChartNumberFormat::text` 写出同样的文本；缺值写成「-」，与 ECharts 自带的提示相同。 */
export function formatChartNumber(format: KxedChartNumberFormat, value: unknown): string {
  if (typeof value === 'string') return value
  if (typeof value !== 'number' || !Number.isFinite(value)) return '-'
  const amount = Math.abs(value) / 10 ** format.shift
  const [integer, fraction] = (format.precision === null ? SHORTEST.format(amount) : fixed(amount, format.precision)).split('.')
  const digits = integer.replace(/\B(?=(\d{3})+$)/g, ',') + (fraction === undefined ? '' : '.' + fraction)
  const sign = value < 0 && /[1-9]/.test(digits) ? '-' : ''
  return sign + format.prefix + digits + format.suffix
}

const fields = (value: unknown): Fields => (value && typeof value === 'object' ? (value as Fields) : {})

// ECharts 的序列与轴都可以写成单个对象。
function entry(option: Fields, key: string, index: number): Fields | undefined {
  const list = option[key]
  const found: unknown = Array.isArray(list) ? list[index] : index === 0 ? list : undefined
  return found && typeof found === 'object' ? (found as Fields) : undefined
}

function formatLabel(label: Fields, type: unknown, write: (value: unknown) => string) {
  const template = label.formatter
  if (typeof template === 'string') {
    if (!template.includes('{c}')) return label
    return {
      ...label,
      formatter: (p: { name?: string; seriesName?: string; percent?: number; value?: unknown }) => {
        const parts: Record<string, string> = { a: p.seriesName ?? '', b: p.name ?? '', c: write(p.value), d: String(p.percent ?? '') }
        return template.replace(/\{([abcd])\}/g, (_, key: string) => parts[key])
      },
    }
  }
  return VALUE_LABELS.has(String(type)) ? { ...label, formatter: (p: { value?: unknown }) => write(p.value) } : label
}

/** 一条轴这一次画出的全部刻度值；读不到时为空。 */
export type AxisTicks = (axis: string, index: number) => number[]

/** 把声明的格式接到数值轴刻度、悬停提示、数据标签与色阶上；选项里已经写了的刻度模板保留，只替换其中的数值。刻度全是整数时不写小数位，有一个带小数就都写，同一条轴的写法才一致。 */
export function applyNumberFormats(option: Fields, formats: NonNullable<KxedChartPayload['meta']['numberFormats']>, ticks: AxisTicks) {
  for (const { axis: key, index, format } of formats.axes) {
    const axis = entry(option, key, index)
    if (!axis) continue
    const label = fields(axis.axisLabel)
    const template = typeof label.formatter === 'string' ? label.formatter : '{value}'
    const write = (value: unknown) => {
      const drawn = ticks(key, index)
      const whole = drawn.length > 0 && drawn.every((tick) => Number.isInteger(tick / 10 ** format.shift))
      return formatChartNumber(whole ? { ...format, precision: 0 } : format, value)
    }
    axis.axisLabel = { ...label, formatter: (value: unknown) => template.replaceAll('{value}', () => write(value)) }
    // 刻度比小数位还密时，相邻刻度会写成同一个数。
    if (format.precision !== null) axis.minInterval ??= 10 ** (format.shift - format.precision)
  }
  formats.series.forEach((declared, index) => {
    const series = entry(option, 'series', index)
    if (!declared || !series) return
    const { format, at } = declared
    const measure = (value: unknown) => formatChartNumber(format, Array.isArray(value) ? value[at] : value)
    series.tooltip = { ...fields(series.tooltip), valueFormatter: measure }
    series.label = formatLabel(fields(series.label), series.type, measure)
    if (series.type === 'heatmap' && option.visualMap) option.visualMap = { ...fields(option.visualMap), formatter: (value: unknown) => formatChartNumber(format, value) }
  })
}
