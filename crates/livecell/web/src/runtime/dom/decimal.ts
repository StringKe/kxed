export function clamp(value: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, value))
}

export function decimalPlaces(text: string): number {
  const dot = text.indexOf('.')
  return dot < 0 ? 0 : text.length - dot - 1
}

export function trimDecimal(text: string, minPlaces: number): string {
  if (!text.includes('.')) return text
  const [whole, fraction] = text.split('.')
  let end = fraction.length
  while (end > minPlaces && fraction[end - 1] === '0') end -= 1
  return end === 0 ? whole : `${whole}.${fraction.slice(0, end)}`
}
