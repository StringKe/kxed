import { fallbackNavigation, withinLivecellBase } from './nav-fallback'
import type { KxedResult } from '#runtime/protocol/index'

export interface LinkNavigateHost {
  navigate(url: string, loading?: HTMLElement, source?: HTMLAnchorElement): Promise<KxedResult>
}

export function multiSortUrl(link: HTMLAnchorElement): string | null {
  return link.dataset?.kxedMultiSortUrl ?? link.getAttribute?.('data-kxed-multi-sort-url') ?? null
}

export function isSameWindowLink(link: HTMLAnchorElement): boolean {
  return !link.download && (!link.target || link.target.toLowerCase() === '_self')
}

export function isShiftMultiSort(link: HTMLAnchorElement, event: { shiftKey?: boolean }): boolean {
  return Boolean(event.shiftKey && multiSortUrl(link))
}

export function canNavigateClick(link: HTMLAnchorElement, event: MouseEvent): boolean {
  const allowShift = isShiftMultiSort(link, event)
  return !event.defaultPrevented && isSameWindowLink(link) && !event.metaKey && !event.ctrlKey && (!event.shiftKey || allowShift) && !event.altKey && event.button === 0
}

export function canNavigateKeydown(link: HTMLAnchorElement, event: KeyboardEvent): boolean {
  return !event.defaultPrevented && isSameWindowLink(link) && event.key === 'Enter' && isShiftMultiSort(link, event) && !event.metaKey && !event.ctrlKey && !event.altKey && !event.repeat
}

// 统一处理左键点击与 Shift+Enter 键盘多列排序导航；detached 或 base 外多列排序仍阻止新窗口并同窗跳转。
export function navigateLink(link: HTMLAnchorElement, event: Event, shiftKey: boolean, host: LinkNavigateHost, onFullPageClick?: (event: Event) => void) {
  const multiSort = multiSortUrl(link)
  const useMultiSort = Boolean(shiftKey && multiSort)
  const targetHref = shiftKey && multiSort ? multiSort : link.href
  let url: URL
  try {
    url = new URL(targetHref, window.location.href)
  } catch {
    return
  }
  if (url.origin !== window.location.origin || url.hash) return
  // 无 page root 或 detached 首屏没有页面连接：普通链接交给浏览器整页跳转，多列排序链接阻止新窗口并同窗跳到目标地址。
  const root = document.querySelector<HTMLElement>('[data-livecell-page]')
  const base = root ? (root.dataset.livecellBase ?? (typeof root.querySelector === 'function' ? root.querySelector<HTMLElement>('[data-livecell-base]')?.dataset.livecellBase : undefined)) : undefined
  if (!root || root.dataset.livecellDetached !== undefined || !withinLivecellBase(url.pathname, base)) {
    if (!useMultiSort) return onFullPageClick?.(event)
    event.preventDefault()
    if (link.dataset.kxedBusy === 'true' || root?.dataset.kxedLeaving !== undefined) return
    window.location.assign(url.href)
    return
  }
  event.preventDefault()
  if (link.dataset.kxedBusy === 'true' || root.dataset.kxedLeaving !== undefined) return
  // 只改查询串的导航（表格排序、翻页、标签筛选）是页内刷新：忙碌写在链接上，由所在区块显示加载遮罩，不出全局进度条、不淡出内容区。
  const inPlace = url.pathname === window.location.pathname
  void host.navigate(url.pathname + url.search, inPlace ? link : undefined, link).catch((error) => {
    fallbackNavigation(url.href, error)
  })
}
