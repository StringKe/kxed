import { isRtl } from '#runtime/dom/direction'

export interface EdgeState {
  start: boolean
  end: boolean
}

// scrollLeft 在从右到左的文字方向下是负数，取绝对值统一成「离起点的距离」。
export function edgeState(scrollLeft: number, clientWidth: number, scrollWidth: number): EdgeState {
  const distance = Math.abs(scrollLeft)
  return { start: distance > 1, end: distance + clientWidth < scrollWidth - 1 }
}

// 点箭头每次滚过可见宽度的四分之三，留下一段上下文；从右到左时起点在右侧，方向取反。
export function arrowStep(side: 'start' | 'end', rtl: boolean, clientWidth: number): number {
  const sign = (side === 'end' ? 1 : -1) * (rtl ? -1 : 1)
  return sign * Math.max(1, Math.round(clientWidth * 0.75))
}

export interface ScrollEdges {
  sync(): void
  clear(): void
  dispose(): void
}

// 横向滚动条的溢出提示：host 上的 data-kxed-edge-start 与 data-kxed-edge-end 表示两端还有被裁掉的内容，host 里 data-kxed-scroll 标出的按钮点一下向该侧滚动一段。内容变化后由调用方再调 sync。
export function scrollEdges(host: HTMLElement, scroller: HTMLElement, enabled: () => boolean = () => true): ScrollEdges {
  const set = (name: string, on: boolean) => {
    if (on) host.setAttribute(name, 'true')
    else host.removeAttribute(name)
  }
  const clear = () => {
    set('data-kxed-edge-start', false)
    set('data-kxed-edge-end', false)
  }
  const sync = () => {
    if (!enabled()) return clear()
    const state = edgeState(scroller.scrollLeft, scroller.clientWidth, scroller.scrollWidth)
    set('data-kxed-edge-start', state.start)
    set('data-kxed-edge-end', state.end)
  }
  const click = (event: Event) => {
    const button = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-kxed-scroll]') : null
    if (!button || !host.contains(button)) return
    const side = button.getAttribute('data-kxed-scroll') === 'end' ? 'end' : 'start'
    const rtl = isRtl(scroller)
    const reduced = typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches
    scroller.scrollBy({ left: arrowStep(side, rtl, scroller.clientWidth), behavior: reduced ? 'auto' : 'smooth' })
  }
  const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(sync) : null
  observer?.observe(scroller)
  const lifetime = new AbortController()
  scroller.addEventListener('scroll', sync, { passive: true, signal: lifetime.signal })
  host.addEventListener('click', click, { signal: lifetime.signal })
  return {
    sync,
    clear,
    dispose() {
      observer?.disconnect()
      lifetime.abort()
      clear()
    },
  }
}
