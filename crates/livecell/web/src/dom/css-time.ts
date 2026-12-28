// CSS 时间值 0.1s 或 100ms 换成毫秒；变量缺失或写错时返回 fallback，各调用方对「取不到」的处理不同（不延时、不出骨架屏、用默认延时）。
export function cssMilliseconds(style: CSSStyleDeclaration, name: string, fallback = 0) {
  const value = style.getPropertyValue(name).trim()
  const amount = Number.parseFloat(value)
  if (!Number.isFinite(amount)) return fallback
  return value.endsWith('ms') ? amount : amount * 1000
}
