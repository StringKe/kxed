import type { KxedPlugin } from '#runtime/behavior/contract'

// Anchor 的滚动高亮与带偏移的平滑滚动。链接与初始当前项由服务端渲染，这里只改 aria-current，每次 morph 后按新 DOM 重建观察，不持有跨 morph 的状态。
const ROOT = '[data-livecell-anchor]'
const LINK = '[data-kxed-anchor-target]'
const THRESHOLDS = [0, 0.25, 0.5, 0.75, 1]

// 最后一个顶边越过偏移线的段落是当前段落；都没越过时没有当前项（页面还在第一个标题之上），滚到底时取最后一个。
export function activeIndex(tops: readonly number[], offset: number, atEnd: boolean) {
  if (tops.length === 0) return -1
  if (atEnd) return tops.length - 1
  let active = -1
  for (let index = 0; index < tops.length; index += 1) if (tops[index] <= offset + 1) active = index
  return active
}

export function scrollTop(targetTop: number, scrollY: number, offset: number) {
  return Math.max(0, Math.round(targetTop + scrollY - offset))
}

function offsetOf(root: Element) {
  const value = Number(root.getAttribute('data-offset'))
  return Number.isFinite(value) && value > 0 ? value : 0
}

function linksOf(root: Element) {
  return Array.from(root.querySelectorAll<HTMLElement>(LINK))
}

function targetOf(link: Element) {
  const id = link.getAttribute('data-kxed-anchor-target')
  return id ? document.getElementById(id) : null
}

export function markActive(links: readonly Element[], active: Element | null) {
  for (const link of links) {
    if (link === active) link.setAttribute('aria-current', 'location')
    else link.removeAttribute('aria-current')
  }
}

function atEnd() {
  const scroller = document.scrollingElement ?? document.documentElement
  return scroller.scrollHeight > window.innerHeight && window.scrollY + window.innerHeight >= scroller.scrollHeight - 1
}

export function refresh(root: Element) {
  const links = linksOf(root)
  const pairs = links.flatMap((link) => {
    const target = targetOf(link)
    return target ? [{ link, target }] : []
  })
  if (pairs.length === 0) return
  const index = activeIndex(
    pairs.map((pair) => pair.target.getBoundingClientRect().top),
    offsetOf(root),
    atEnd(),
  )
  markActive(links, index < 0 ? null : pairs[index].link)
}

function observe(root: Element) {
  const targets = linksOf(root).flatMap((link) => {
    const target = targetOf(link)
    return target ? [target] : []
  })
  if (typeof IntersectionObserver !== 'function' || targets.length === 0) return () => {}
  // 观察区顶边下移到偏移线，段落越过这条线时比例变化触发重算。
  const observer = new IntersectionObserver(() => refresh(root), { rootMargin: '-' + offsetOf(root) + 'px 0px 0px 0px', threshold: THRESHOLDS })
  for (const target of targets) observer.observe(target)
  return () => observer.disconnect()
}

function reducedMotion() {
  return typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

function click(root: HTMLElement, event: MouseEvent) {
  if (event.defaultPrevented || event.button !== 0 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  const link = event.target instanceof Element ? event.target.closest<HTMLElement>(LINK) : null
  if (!link || link.closest(ROOT) !== root) return
  const target = targetOf(link)
  // 目标不在本页时交还浏览器，普通片段导航仍然成立。
  if (!target) return
  event.preventDefault()
  window.scrollTo({
    top: scrollTop(target.getBoundingClientRect().top, window.scrollY, offsetOf(root)),
    behavior: reducedMotion() ? 'auto' : 'smooth',
  })
  // 焦点跟到目标章节，下一次 Tab 与读屏从那里继续；标题与区块本身不可聚焦，补 tabindex=-1。
  if (target.tabIndex < 0) target.tabIndex = -1
  target.focus({ preventScroll: true })
  const href = link.getAttribute('href')
  if (href) history.replaceState(history.state, '', href)
  markActive(linksOf(root), link)
}

export const anchorPlugin: KxedPlugin = {
  name: 'kxed:anchor',
  setup(kxed) {
    const spies: Array<() => void> = []
    const sync = () => {
      for (const dispose of spies.splice(0)) dispose()
      for (const root of Array.from(document.querySelectorAll(ROOT))) spies.push(observe(root))
    }
    const disposeClick = kxed.directive('anchor', ['click'], (root, event) => click(root, event as MouseEvent))
    const disposeMorph = kxed.hook('morph.updated', sync)
    const lifetime = new AbortController()
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', sync, { once: true, signal: lifetime.signal })
    else sync()
    return () => {
      disposeClick()
      disposeMorph()
      lifetime.abort()
      for (const dispose of spies.splice(0)) dispose()
    }
  },
}
