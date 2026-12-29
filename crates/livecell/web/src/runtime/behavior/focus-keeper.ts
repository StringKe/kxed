import { nextFrame } from '#runtime/dom/frame'
import { FOCUS_ANCHOR } from '#runtime/dom/patch-guards'
import { FOCUSABLE } from './alpine'

// 从焦点元素往上的每一层。元素被摘掉后位置就查不到了，要在更新之前记下。
interface Step {
  node: Element
  key: string
  index: number
  next: Element | null
}

export type FocusPlace = () => HTMLElement | null

const MAIN = 'kxed-main-content'
const NOTICES = '.kxed-notifications'
const FIELD = '[data-livecell-field]'
const BLOCKED = ':disabled,[inert],[inert] *'
const REGION = 'main,section,form,fieldset,dialog,[role=dialog],[role=alertdialog],[role=region],[role=tabpanel],[role=group]:is([aria-label],[aria-labelledby])'
const NAMED = 'main,fieldset,[aria-label],[aria-labelledby]'
const HEADING = 'h1,h2,h3,h4,h5,h6,[role=heading]'

let started = false
let current: { from: HTMLElement; place: FocusPlace } | null = null

const alive = (element: Element) => element.isConnected && !element.matches(BLOCKED + ',[hidden],[hidden] *')

function reachable(element?: Element | null): element is HTMLElement {
  return element instanceof HTMLElement && element.isConnected && !element.matches(BLOCKED) && element.checkVisibility({ visibilityProperty: true })
}

// 与 morph 认节点用的是同一组标识。
const keyOf = (element: Element) => element.getAttribute('data-kx-key') ?? element.getAttribute('data-livecell-key') ?? element.getAttribute('data-livecell-id') ?? element.id

function trail(from: Element) {
  const steps: Step[] = []
  for (let node: Element | null = from; node && node !== document.body; node = node.parentElement) {
    let index = 0
    for (let before = node.previousElementSibling; before; before = before.previousElementSibling) index += 1
    steps.push({ node, key: keyOf(node), index, next: node.nextElementSibling })
  }
  return steps
}

// 没有 class 的 div 与 span 只是排版容器，相邻不代表是同一类条目。
function sameKind(left: Element, right: Element) {
  return left.tagName === right.tagName && left.classList[0] === right.classList[0] && (left.classList.length > 0 || !left.matches('div,span'))
}

function firstIn(scope: Element) {
  if (scope.querySelector('main')) return null
  if (scope.matches(FOCUSABLE) && reachable(scope)) return scope
  return Array.from(scope.querySelectorAll<HTMLElement>(FOCUSABLE)).find(reachable) ?? null
}

function childLike(parent: Element, { key, index }: Step) {
  const same = key === '' ? undefined : Array.from(parent.children).find((child) => keyOf(child) === key)
  return same ?? parent.children[index]
}

// 在顶替上来的节点或相邻条目里走同样的路径找同一个控件；走不到底时，从走到的最深一层起取第一个可聚焦的。
function counterpart(container: Element, steps: Step[], level: number) {
  const walked = [container]
  for (let at = level - 1; at >= 0; at -= 1) {
    const child = childLike(walked[0], steps[at])
    if (child?.tagName !== steps[at].node.tagName) break
    walked.unshift(child)
  }
  const [same] = walked
  if (walked.length === level + 1 && reachable(same) && (same.tabIndex >= 0 || same.hasAttribute('tabindex'))) return same
  for (const scope of walked) {
    const found = firstIn(scope)
    if (found) return found
  }
  return null
}

// 被摘掉的那一层：依次试同标识的新节点、占了它位置的节点、排在它前面的同类条目。
function replacement(parent: Element, steps: Step[], level: number) {
  const gone = steps[level]
  const { children } = parent
  const slot = children[gone.index]
  const before = children[Math.min(gone.index, children.length) - 1]
  const options = [childLike(parent, { ...gone, index: -1 }), slot && (slot !== gone.next || sameKind(gone.node, slot)) ? slot : undefined, before && sameKind(gone.node, before) ? before : undefined]
  for (const option of options) {
    const found = option && counterpart(option, steps, level)
    if (found) return found
  }
  return null
}

// 标题与区域本来不接受焦点，补一个 tabindex；标记让 morph 留着它。
function anchored(element: HTMLElement) {
  if (!element.hasAttribute('tabindex')) {
    element.tabIndex = -1
    element.setAttribute(FOCUS_ANCHOR, '')
  }
  return element
}

function landing(from: Element | null) {
  for (let region = from?.closest(REGION); region; region = region.parentElement?.closest(REGION)) {
    const headings = Array.from(region.querySelectorAll<HTMLElement>(HEADING)).filter(reachable)
    const heading = headings.find((item) => item.matches('h1')) ?? headings[0]
    if (heading) return anchored(heading)
    if (region.matches(NAMED) && reachable(region)) return anchored(region)
  }
  return null
}

function successor(steps: Step[]) {
  const at = steps.findIndex(({ node }) => node.isConnected)
  if (at < 0) return null
  const replaced = at > 0 ? replacement(steps[at].node, steps, at - 1) : null
  if (replaced) return replaced
  for (let level = at; level < steps.length; level += 1) {
    const { node } = steps[level]
    const inField = node.matches(FIELD) ? firstIn(node) : null
    if (inField) return inField
    if (node.matches(REGION)) break
    for (const sibling of [node.previousElementSibling, node.nextElementSibling]) {
      const found = sibling && sameKind(node, sibling) ? counterpart(sibling, steps, level) : null
      if (found) return found
    }
  }
  return landing(steps[at].node)
}

/** 记下 `from` 现在的位置；之后调用返回值取焦点该去的元素：它还能聚焦就是它自己，否则是接替它的控件或所在区域的标题。 */
export function focusPlace(from: HTMLElement): FocusPlace {
  const steps = trail(from)
  return () => (reachable(from) ? from : successor(steps))
}

/** 主内容区的标题，没有标题时是主内容区自己；页面没有主内容区时是 null。 */
export const mainLanding = () => landing(document.getElementById(MAIN))

// 通知关闭后的焦点由通知栈自己交接。
export function rememberFocus() {
  if (!started) return
  const from = document.activeElement
  if (from instanceof HTMLElement && from !== document.body) current = from.closest(NOTICES) ? null : { from, place: focusPlace(from) }
}

function recover() {
  const active = document.activeElement
  if (!current || (active && active !== document.body && active !== current.from) || reachable(current.from)) return
  ;(current.place() ?? mainLanding())?.focus({ preventScroll: true })
}

/** 焦点所在元素被换掉、摘掉或停用时接住焦点。看的是 DOM 变化，服务端更新与组件自己重建列表都算；等一帧再动手，组件自己会还焦点的不抢。 */
export function startFocusKeeper() {
  if (started || typeof MutationObserver !== 'function') return
  started = true
  document.addEventListener('focusin', rememberFocus)
  document.addEventListener('focusout', () => {
    const left = current
    // 元素还在就是用户自己离开的，之后的更新不把焦点拉回来。
    queueMicrotask(() => {
      if (left && left === current && alive(left.from) && document.activeElement !== left.from) current = null
    })
  })
  let waiting = false
  new MutationObserver(() => {
    if (waiting || !current || alive(current.from)) return
    waiting = true
    nextFrame(() => {
      waiting = false
      recover()
    })
  }).observe(document, { childList: true, subtree: true, attributeFilter: ['disabled', 'inert', 'hidden'] })
}
