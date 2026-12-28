import type { KxedHooks } from '#runtime/behavior/hooks'

// 一个标签页里记住的地址数上限，按最近离开的顺序淘汰。
const LIMIT = 32

// 站内换页时记下离开那一页的滚动位置，之后回到同一地址（返回列表、取消回详情、浏览器后退）时恢复；
// 新页面的 morph 完成后恢复滚动位置并立即清除，从侧栏重新进入时回到页顶。
export function rememberScroll(hooks: KxedHooks): void {
  const positions = new Map<string, number>()
  let current = locationKey(window.location.href)
  let changed = false
  hooks.core('page.changed', () => {
    positions.delete(current)
    positions.set(current, window.scrollY)
    const oldest = positions.keys().next()
    if (positions.size > LIMIT && !oldest.done) positions.delete(oldest.value)
    changed = true
  })
  hooks.core('message.received', () => {
    if (!changed) return
    changed = false
    const left = current
    current = locationKey(window.location.href)
    // 原地址重挂由 remount 自己恢复滚动，这里只处理换到另一地址。
    const top = positions.get(current)
    positions.delete(current)
    if (top === undefined || current === left || document.querySelector('[data-kxed-secret-reveal="once"], [data-kxed-resource-feedback]')) return
    if (typeof window.requestAnimationFrame === 'function') {
      window.requestAnimationFrame(() => window.scrollTo(window.scrollX, top))
    } else {
      window.scrollTo(window.scrollX, top)
    }
  })
}

// 路径加排序后的查询：同一列表的筛选参数先后不同，仍是同一个地址。
export function locationKey(href: string): string {
  const url = new URL(href, window.location.href)
  url.searchParams.sort()
  return url.pathname + url.search
}
