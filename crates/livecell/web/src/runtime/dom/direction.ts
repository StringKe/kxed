export function isRtl(element: Element) {
  return getComputedStyle(element).direction === 'rtl'
}
