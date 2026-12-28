import type { KxedHooks } from '#runtime/behavior/hooks'
import { showRouteProgress } from '#runtime/ui/route-progress'

const NAV_LOADING = 'data-kxed-nav-loading'
const ARIA_BUSY = 'aria-busy'
// 普通 <a> 触发服务端文件下载（Content-Disposition: attachment）时不会卸载页面，超时后自动复位防卡死。
const FULL_PAGE_RESET_MS = 15000

function restoreAttribute(element: Element, name: string, previous: string | null) {
  if (!element.isConnected) return
  if (previous === null) element.removeAttribute?.(name)
  else element.setAttribute(name, previous)
}

/** 立即给被点击的导航链接标记加载态与 aria-busy，不抢焦点、不改导航语义；返回幂等的清理函数。 */
export function markNavLoading(link: Element): () => void {
  const previousBusy = link.getAttribute?.(ARIA_BUSY) ?? null
  link.setAttribute(NAV_LOADING, 'true')
  link.setAttribute(ARIA_BUSY, 'true')
  let cleared = false
  return () => {
    if (cleared) return
    cleared = true
    restoreAttribute(link, NAV_LOADING, null)
    restoreAttribute(link, ARIA_BUSY, previousBusy)
  }
}

/** 仅放行未被拦截的普通左键同源全页导航链接；忽略新标签、下载、修饰键、跨源、非 HTTP(S) 与同页 #hash。 */
export function shouldShowFullPageFeedback(link: HTMLAnchorElement, event: MouseEvent): boolean {
  if (event.defaultPrevented || event.button !== 0) return false
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return false
  if (link.download || link.hasAttribute?.('download')) return false
  if (link.target && link.target.toLowerCase() !== '_self') return false
  const rawHref = link.getAttribute?.('href')?.trim()
  if (rawHref === '' || rawHref?.startsWith('#')) return false
  let url: URL
  try {
    url = new URL(link.href, window.location.href)
  } catch {
    return false
  }
  if ((url.protocol !== 'http:' && url.protocol !== 'https:') || url.origin !== window.location.origin) return false
  if (url.pathname === window.location.pathname && url.search === window.location.search && url.hash) return false
  return true
}

/** 覆盖普通同源 <a> 全页跳转的 0ms 加载反馈，并在 pageshow（含 bfcache）、page.changed 与销毁时彻底复位。 */
export class FullPageNavFeedback {
  private cleanups: Array<(immediate?: boolean) => void> = []
  private resetTimer = 0
  private readonly onPageShow = () => this.reset(true)

  constructor(private readonly hooks: KxedHooks) {}

  start(listenClicks = false) {
    if (listenClicks) document.addEventListener('click', (event) => this.handleClick(event))
    window.addEventListener('pageshow', this.onPageShow)
    this.hooks.core('page.changed', () => this.reset(false))
    this.hooks.core('runtime.destroyed', () => this.reset(true))
  }

  handleClick(event: Event) {
    if (!(event.target instanceof Element)) return
    const link = event.target.closest<HTMLAnchorElement>('a[href]')
    if (!link || !shouldShowFullPageFeedback(link, event as MouseEvent)) return
    this.begin(link)
  }

  begin(link?: Element | null) {
    this.reset(true)
    this.cleanups.push(showRouteProgress())
    if (link) this.cleanups.push(markNavLoading(link))
    this.resetTimer = window.setTimeout(() => this.reset(false), FULL_PAGE_RESET_MS)
  }

  reset(immediate = true) {
    if (this.resetTimer) {
      window.clearTimeout(this.resetTimer)
      this.resetTimer = 0
    }
    const pending = this.cleanups.splice(0)
    for (const cleanup of pending) cleanup(immediate)
  }
}
