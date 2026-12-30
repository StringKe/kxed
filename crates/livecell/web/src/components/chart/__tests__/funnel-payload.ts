import type { KxedChartPayload } from '#runtime/behavior/contract'
import shared from './funnel-cases.json'
import formats from './number-format-cases.json'

export const FUNNEL_CASES = shared
export type FunnelCase = keyof typeof shared

/** 与服务端 `build_funnel` 输出相同的版式，标签宽度由两边共用的样例核对。 */
export function funnelPayload(name: FunnelCase): KxedChartPayload {
  const { stages, values, width } = shared[name]
  const series = {
    type: 'funnel',
    left: width + 16,
    right: 8,
    top: 16,
    bottom: 16,
    sort: 'none',
    gap: 3,
    label: { show: true, position: 'left', formatter: '{b} ({c})', width, overflow: 'break' },
    labelLine: { show: false },
    labelLayout: { x: 8, align: 'left' },
    animationDurationUpdate: 0,
    data: stages.map((stage, index) => ({ name: stage, value: values[index] })),
  }
  return {
    option: { legend: { show: false }, series: [series] },
    meta: name === 'formatted' ? { numberFormats: { axes: [], series: [{ format: formats.number.format, at: 1 }] } } : {},
    renderer: 'svg',
    theme: 'light',
    ariaLabel: 'Funnel',
    events: {},
  }
}
