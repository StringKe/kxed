import { stepIndex } from '#runtime/dom/roving'
import { isRtl } from '#runtime/dom/direction'
import type { KxedPlugin } from '#runtime/behavior/contract'
import { scrollEdges, type ScrollEdges } from '#runtime/behavior/scroll-edges'

const STEPS: Record<string, [number, number]> = { ArrowRight: [1, 0], ArrowLeft: [-1, 0], ArrowDown: [0, 1], ArrowUp: [0, -1] }
const LIST = '[data-livecell-tabs]'
const TAB = '[role=tab]'
const PANEL = '[role=tabpanel]'
const FILTER = '.kxed-tab-group-filter'

// 面板里出错的字段数写到它的页签上，CSS 据此画红色计数；同一字段的多个 aria-invalid 载体只算一次。
function markErrors(panel: Element) {
  const labelledBy = panel.getAttribute('aria-labelledby')
  const tab = labelledBy ? document.getElementById(labelledBy) : null
  if (!tab) return
  const fields = new Set<Element>()
  for (const invalid of Array.from(panel.querySelectorAll('[aria-invalid="true"]'))) fields.add(invalid.closest('[data-livecell-field]') ?? invalid)
  writeErrors(tab, fields.size)
  for (const total of Array.from(document.querySelectorAll(`${FILTER} [aria-controls~="${CSS.escape(panel.id)}"]`))) markTotal(total)
}

function writeErrors(target: Element, count: number) {
  if (count > 0) {
    target.setAttribute('data-kxed-errors', String(count))
    // CSS 画的计数读屏只会念成一个孤立数字，所以用 aria-label 整个换掉名称。
    const label = target.closest(LIST)?.getAttribute('data-kxed-errors-label')
    if (!label) return
    const text = Array.from(target.childNodes, (node) => (node.nodeType === Node.COMMENT_NODE ? '' : (node.textContent ?? '').trim()))
    target.setAttribute('aria-label', [...text.filter(Boolean), label, count].join(' '))
  } else if (target.hasAttribute('data-kxed-errors')) {
    target.removeAttribute('data-kxed-errors')
    target.removeAttribute('aria-label')
  }
}

// 筛选页签的 aria-controls 列出本组全部面板，组内错误数加在一起，页签被收起时也看得到。
function markTotal(total: Element) {
  const panels = (total.getAttribute('aria-controls') ?? '').split(' ')
  const count = (id: string) => Number(document.getElementById(document.getElementById(id)?.getAttribute('aria-labelledby') ?? '')?.getAttribute('data-kxed-errors') ?? 0)
  writeErrors(
    total,
    panels.reduce((sum, id) => sum + count(id), 0),
  )
}

function markAround(node: Node) {
  const start = node instanceof Element ? node : node.parentElement
  for (let panel = start?.closest(PANEL) ?? null; panel; panel = panel.parentElement?.closest(PANEL) ?? null) markErrors(panel)
}

// 有可关闭页签时 role="tablist" 不在页签条上，方向改写在 data-kxed-orientation。
function vertical(list: Element) {
  return list.matches('[aria-orientation="vertical"],[data-kxed-orientation="vertical"]')
}

function tabsOf(list: Element) {
  return Array.from(list.querySelectorAll<HTMLElement>(TAB))
}

function usable(tabs: HTMLElement[]) {
  return tabs.filter((tab) => !tab.hasAttribute('disabled') && !tab.closest('[hidden]'))
}

// 点关闭按钮与按 Delete 都走这里。更新按位置复用节点，焦点留在关闭按钮上会落到下一个页签的关闭按钮，先交给页签本身。
function closing(list: Element, event: Event) {
  const tab = event.target instanceof Element ? event.target.closest('.kxed-tab-close')?.previousElementSibling : null
  if (!(tab instanceof HTMLElement)) return
  tab.focus()
  // 浏览器里按位置记选中项，关掉末尾的选中页签后没有面板对得上，先改选前一个。链接页签由服务端决定选中项，点它会跳页。
  if (tab.getAttribute('aria-selected') !== 'true' || tab.hasAttribute('href')) return
  const tabs = tabsOf(list)
  if (tabs.at(-1) === tab) usable(tabs.slice(0, -1)).at(-1)?.click()
}

function keydown(list: HTMLElement, event: KeyboardEvent) {
  const key = event.key
  const tab = event.target instanceof Element ? event.target.closest<HTMLElement>(TAB) : null
  // Mac 键盘的删除键发的是 Backspace。
  if (key === 'Delete' || key === 'Backspace') {
    if (tab?.getAttribute('aria-keyshortcuts') !== 'Delete') return
    event.preventDefault()
    ;(tab.nextElementSibling as HTMLElement | null)?.click()
    return
  }
  const tabs = usable(tabsOf(list))
  const index = tabs.indexOf(document.activeElement as HTMLElement)
  if (index < 0) return
  const rawStep = STEPS[key] ? STEPS[key][vertical(list) ? 1 : 0] : 0
  const step = !vertical(list) && isRtl(list) ? -rawStep : rawStep
  // 方向键已换算成「前进/后退」，交给 stepIndex 循环取下一项。
  const move = key === 'Home' || key === 'End' ? key : step > 0 ? 'ArrowDown' : step < 0 ? 'ArrowUp' : null
  if (!move) return
  event.preventDefault()
  tabs[stepIndex(index, tabs.length, move)].focus()
}

// 每条页签条上次滚到的当前页签：页面更新没有换掉它时不再滚，用户自己滚到的位置不会被拉回。
const followed = new WeakMap<Element, Element>()

// 溢出一侧渐隐的宽度，与 livecell.css 里的 2rem 相同；滚进来的页签要停在渐隐区之外。
const FADE = 32
const edges = new WeakMap<HTMLElement, ScrollEdges>()

// 更新会按服务端的 HTML 抹掉溢出标记，每次同步都重算；滚动与宽度变化由 scrollEdges 自己跟。
function markEdges(list: HTMLElement) {
  if (vertical(list)) return
  let state = edges.get(list)
  if (!state) {
    edges.set(list, (state = scrollEdges(list, list)))
    list.addEventListener('wheel', wheel, { passive: false })
  }
  state.sync()
}

// 普通滚轮只有纵向量，指针在页签条上时换成横向滚动；滚不动了就不拦，页面接着滚。带横向量的触控板、Shift 加滚轮和 Ctrl 缩放留给浏览器。
function wheel(event: WheelEvent) {
  if (event.deltaX || !event.deltaY || event.shiftKey || event.ctrlKey) return
  const list = event.currentTarget as HTMLElement
  const unit = [1, 16, list.clientWidth][event.deltaMode]
  const from = list.scrollLeft
  list.scrollLeft += event.deltaY * unit * (isRtl(list) ? -1 : 1)
  if (list.scrollLeft !== from) event.preventDefault()
}

// 把当前页签滚进可见范围。只动页签条自己的横向位置，scrollIntoView 会连整页一起滚。藏着的页签条量不出位置，等它显示时再滚。
function follow(list: Element) {
  const tab = list.querySelector(`${TAB}[aria-selected="true"]`)
  if (!tab || followed.get(list) === tab || list.clientWidth === 0) return
  followed.set(list, tab)
  const box = list.getBoundingClientRect()
  const { left, right } = (tab.closest('.kxed-tab-item') ?? tab).getBoundingClientRect()
  const [before, after] = [left - box.left - FADE, right - box.right + FADE]
  if (before < 0) list.scrollLeft += before
  else if (after > 0) list.scrollLeft += Math.min(after, before)
}

const followAll = () => document.querySelectorAll(LIST).forEach(follow)

// 页签列表 `data-livecell-tabs` 的键盘行为按 WAI-ARIA tabs 的手动激活：方向键与 Home/End 只移动焦点，Enter 与 Space 经原生 click 切换；声明了 aria-keyshortcuts="Delete" 的页签按 Delete 或 Backspace 点击紧随其后的关闭按钮；关闭按钮被点击时焦点交给它的页签。
export const tabsPlugin: KxedPlugin = {
  name: 'kxed:tabs',
  setup(kxed) {
    const sync = (scope: ParentNode) => {
      // morph 按服务端 HTML 改回页签属性会抹掉计数，面板内容也可能整块换掉，这里统一重算。
      for (const panel of Array.from(scope.querySelectorAll(PANEL))) markErrors(panel)
      if (scope instanceof Element) markAround(scope)
      // 筛选组件与面板分处两地，只更新筛选组件时也要补回合计。
      const lists = Array.from(scope.querySelectorAll<HTMLElement>(LIST))
      const owner = scope instanceof Element ? scope.closest<HTMLElement>(LIST) : null
      if (owner) lists.push(owner)
      for (const total of lists.filter((list) => list.matches(FILTER)).flatMap(tabsOf)) markTotal(total)
      for (const list of lists) {
        follow(list)
        markEdges(list)
      }
    }
    // 客户端校验与局部页签不经 morph，直接改 aria-invalid 与 aria-selected，只有观察属性才跟得上。
    const changes =
      typeof MutationObserver === 'function'
        ? new MutationObserver((records) => {
            for (const record of records) if (record.attributeName === 'aria-invalid') markAround(record.target)
            // 面板由 Alpine 随后才显示，下一帧里嵌的页签条才量得出位置。
            if (records.some(({ attributeName, target }) => attributeName === 'aria-selected' && (target as Element).matches(TAB))) requestAnimationFrame(followAll)
          })
        : null
    changes?.observe(document.documentElement, { subtree: true, attributes: true, attributeFilter: ['aria-invalid', 'aria-selected'] })
    const whole = () => sync(document)
    const disposeDirective = kxed.directive('tabs', ['keydown', 'click'], (list, event) => (event.type === 'click' ? closing(list, event) : keydown(list, event as KeyboardEvent)))
    const disposeMorph = kxed.hook('morph.updated', (detail) => {
      const element = (detail as { element?: unknown } | null)?.element
      if (element instanceof Element) sync(element)
    })
    const lifetime = new AbortController()
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', whole, { once: true, signal: lifetime.signal })
    else whole()
    return () => {
      disposeDirective()
      disposeMorph()
      lifetime.abort()
      changes?.disconnect()
    }
  },
}
