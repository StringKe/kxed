import { stepIndex } from '../dom/roving'
import { isRtl } from '../dom/direction'
import type { KxedPlugin } from './hooks'

const STEPS: Record<string, [number, number]> = { ArrowRight: [1, 0], ArrowLeft: [-1, 0], ArrowDown: [0, 1], ArrowUp: [0, -1] }
const LIST = '[data-livecell-tabs]'
const TAB = '[role=tab]'
const INK = '.kxed-tab-ink'
const PANEL = '[role=tabpanel]'
const GROUP = '.kxed-tab-group'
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
  if (count > 0) target.setAttribute('data-kxed-errors', String(count))
  else target.removeAttribute('data-kxed-errors')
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

function vertical(list: Element): boolean {
  return list.getAttribute('aria-orientation') === 'vertical'
}

function tabsOf(list: Element): HTMLElement[] {
  return Array.from(list.querySelectorAll<HTMLElement>(TAB))
}

export function selectedTab(list: Element): HTMLElement | null {
  return tabsOf(list).find((tab) => tab.getAttribute('aria-selected') === 'true') ?? null
}

// 偏移相对 tablist 的滚动原点，页签条横向滚动时 ink 随内容一起滚动；RTL 下按右缘与负向 scrollLeft 计算。
export function inkMetrics(list: Element, tab: Element): { offset: number; length: number } {
  const listBox = list.getBoundingClientRect()
  const tabBox = tab.getBoundingClientRect()
  if (vertical(list)) return { offset: tabBox.top - listBox.top + list.scrollTop, length: tabBox.height }
  const inset = frameInset(tab)
  const length = tabBox.width - inset * 2
  if (isRtl(list)) return { offset: tabBox.right - inset - listBox.right + list.scrollLeft, length }
  return { offset: tabBox.left + inset - listBox.left + list.scrollLeft, length }
}

// 带框的组里 ink 只跟文字一样宽，避开外框的圆角。
function frameInset(tab: Element): number {
  const frame = tab.closest(GROUP)
  return frame && !frame.hasAttribute('data-kxed-bare') ? parseFloat(getComputedStyle(tab).paddingInlineStart) : 0
}

// ink 是 1px 宽的线段，长度写成 scale 倍数，滑动因此只过渡 transform。data-kxed-ink 出现后 CSS 才隐藏逐个页签的底线，没有脚本时页签仍有选中线。
export function placeInk(list: HTMLElement, tab: Element | null) {
  writeInk(list, measureInk(list, tab))
}

function measureInk(list: HTMLElement, tab: Element | null) {
  return tab && list.querySelector(INK) ? inkMetrics(list, tab) : null
}

function writeInk(list: HTMLElement, metrics: { offset: number; length: number } | null) {
  if (!metrics) return
  const [offsetName, lengthName] = vertical(list) ? ['--kxed-ink-top', '--kxed-ink-height'] : ['--kxed-ink-left', '--kxed-ink-width']
  list.style.setProperty(offsetName, metrics.offset + 'px')
  list.style.setProperty(lengthName, String(metrics.length))
  list.setAttribute('data-kxed-ink', '')
}

// 先量完全部列表再统一写，写 style 不会在两次读几何之间触发重排。
function placeAll(lists: Iterable<HTMLElement>) {
  const measured = Array.from(lists, (list) => [list, measureInk(list, selectedTab(list))] as const)
  for (const [list, metrics] of measured) writeInk(list, metrics)
}

function keydown(list: HTMLElement, event: KeyboardEvent) {
  const key = event.key
  const tab = event.target instanceof Element ? event.target.closest<HTMLElement>(TAB) : null
  if (key === 'Delete') {
    if (!tab || tab.getAttribute('aria-keyshortcuts') !== 'Delete') return
    event.preventDefault()
    ;(tab.nextElementSibling as HTMLElement | null)?.click()
    return
  }
  const tabs = tabsOf(list).filter((candidate) => !candidate.hasAttribute('disabled') && !candidate.closest('[hidden]'))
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

// Alpine 局部模式下 aria-selected 在点击之后才异步更新，点击路径因此直接量被点的页签。
function click(list: HTMLElement, event: Event) {
  const tab = event.target instanceof Element ? event.target.closest<HTMLElement>(TAB) : null
  if (tab && !tab.hasAttribute('disabled')) placeInk(list, tab)
}

// 页签列表 `data-livecell-tabs` 的键盘行为按 WAI-ARIA tabs 的手动激活：方向键与 Home/End 只移动焦点，Enter 与 Space 经原生 click 切换；声明了 aria-keyshortcuts="Delete" 的页签按 Delete 点击紧随其后的关闭按钮。
export const tabsPlugin: KxedPlugin = {
  name: 'kxed:tabs',
  setup(kxed) {
    // 字体加载与视口变化会改页签宽度而不改 tablist 尺寸，因此观察每个页签；整个插件只用这一个观察器。
    const observed = new Set<Element>()
    const observer =
      typeof ResizeObserver === 'function'
        ? new ResizeObserver((entries) => {
            const lists = new Set<HTMLElement>()
            for (const entry of entries) {
              const list = entry.target.closest<HTMLElement>(LIST)
              if (list) lists.add(list)
            }
            placeAll(lists)
          })
        : null
    // 只处理 scope 里与包住 scope 的页签列表；morph 换掉的页签不再观察。
    const sync = (scope: ParentNode) => {
      const lists = Array.from(scope.querySelectorAll<HTMLElement>(LIST))
      const owner = scope instanceof Element ? scope.closest<HTMLElement>(LIST) : null
      if (owner) lists.push(owner)
      placeAll(lists)
      // morph 按服务端 HTML 改回页签属性会抹掉计数，面板内容也可能整块换掉，这里统一重算。
      for (const panel of Array.from(scope.querySelectorAll(PANEL))) markErrors(panel)
      if (scope instanceof Element) markAround(scope)
      // 筛选组件与面板分处两地，只更新筛选组件时也要补回合计。
      for (const total of lists.filter((list) => list.matches(FILTER)).flatMap(tabsOf)) markTotal(total)
      if (!observer) return
      for (const tab of observed) {
        if (tab.isConnected) continue
        observer.unobserve(tab)
        observed.delete(tab)
      }
      // 切组时组名收起会推动页签而不改页签宽度，分组外框也要观察。
      for (const item of lists.flatMap((list) => [...tabsOf(list), ...Array.from(list.querySelectorAll(GROUP))])) {
        if (observed.has(item)) continue
        observed.add(item)
        observer.observe(item)
      }
    }
    // 客户端校验不经 morph 直接改 aria-invalid，只有观察属性才跟得上。
    const invalid =
      typeof MutationObserver === 'function'
        ? new MutationObserver((records) => {
            for (const record of records) markAround(record.target)
          })
        : null
    invalid?.observe(document.documentElement, { subtree: true, attributes: true, attributeFilter: ['aria-invalid'] })
    const whole = () => sync(document)
    const disposeDirective = kxed.directive('tabs', ['keydown', 'click'], (list, event) => {
      if (event.type === 'click') click(list, event)
      else keydown(list, event as KeyboardEvent)
    })
    // morph 按服务端 HTML 改回 tablist 的属性，写在上面的 ink 变量要重算；没有涉及页签的 morph 不量几何。
    const disposeMorph = kxed.hook('morph.updated', (detail) => {
      const element = (detail as { element?: unknown } | null)?.element
      if (element instanceof Element) sync(element)
    })
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', whole, { once: true })
    else whole()
    return () => {
      disposeDirective()
      disposeMorph()
      document.removeEventListener('DOMContentLoaded', whole)
      observer?.disconnect()
      invalid?.disconnect()
      observed.clear()
    }
  },
}
