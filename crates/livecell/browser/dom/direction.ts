// 无 getComputedStyle 的测试替身退回到祖先 dir 属性。
export function isRtl(element: Element): boolean {
  if (typeof getComputedStyle === 'function') {
    try {
      return getComputedStyle(element).direction === 'rtl'
    } catch {
      // 替身的 getComputedStyle 可能抛错，同样走 dir 属性。
    }
  }
  return element.closest?.('[dir]')?.getAttribute('dir')?.toLowerCase() === 'rtl'
}
