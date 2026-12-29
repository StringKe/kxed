import { enterTopLayer, leaveTopLayer } from '#runtime/dom/top-layer'
import { markStack, releaseFocus } from './notice-focus'

// 服务端删掉的带 key 通知先播放离场再移出 DOM。morph 会直接摘掉不在新 HTML 里的节点，所以在 morph 前写 data-state="leaving" 并记下位置，morph 后放回原处，离场动画的 animationend 后再移除。
// 通知只经 engine 的 livecell-notifications 目标投递，其他 morph 目标不扫描。
const NOTIFICATIONS = 'livecell-notifications'
const LEAVING = '.kxed-notification[data-livecell-key]'
const STACK = '.kxed-notifications'
const NOTIFICATION = '.kxed-notification'
// runtime 自建的通知不在服务端 HTML 里：morph 摘掉后原样放回通知栈。
const RUNTIME = '.kxed-notification[data-livecell-runtime]'
const KEY = /data-livecell-key="([^"]*)"/g
const ENTITY = /&(amp|quot|#39|lt|gt);/g
const ENTITIES: Record<string, string> = { '&amp;': '&', '&quot;': '"', '&#39;': "'", '&lt;': '<', '&gt;': '>' }

interface Held {
  node: HTMLElement
  parent: Element
  after: Element | null
  elapsed: number | null
}

function keysIn(html: string) {
  const keys = new Set<string>()
  KEY.lastIndex = 0
  for (let match = KEY.exec(html); match; match = KEY.exec(html)) keys.add(match[1].replace(ENTITY, (entity) => ENTITIES[entity]))
  return keys
}

// 放回时接在前面最近一个仍在或同样离场的兄弟之后，前面没有时放在父元素最前：
// 同一次 morph 里新插到它原位置的通知排在它后面，连续离场的几条保持原顺序。
function anchor(node: Element, kept: ReadonlySet<string | null>, held: Set<Element>) {
  for (let sibling = node.previousElementSibling; sibling; sibling = sibling.previousElementSibling) {
    if (held.has(sibling) || kept.has(sibling.getAttribute('data-livecell-key'))) return sibling
  }
  return null
}

// 有通知的栈每次变动都重新进顶层，新通知才盖得住已打开的浮层。空栈留在普通流里：没打开的 popover 不显示，读屏听不到里面的播报区。
function syncStack(stack: HTMLElement) {
  const filled = Boolean(stack.querySelector(NOTIFICATION))
  if (filled) enterTopLayer(stack)
  else leaveTopLayer(stack)
  markStack(stack, filled)
}

function syncStacks() {
  if (typeof document === 'undefined') return
  for (const stack of document.querySelectorAll<HTMLElement>(STACK)) syncStack(stack)
}

// 等当前这段脚本跑完再看：取到栈的一方接着才放通知，换一条提示时先摘旧的再放新的，中间的空栈不算。
function syncStackSoon(stack?: HTMLElement | null) {
  if (stack) queueMicrotask(() => syncStack(stack))
}

function removeItem(node: HTMLElement) {
  const stack = node.closest<HTMLElement>(STACK)
  node.remove()
  syncStackSoon(stack)
}

// 行内写实测高度，给收拢高度的关键帧一个起点。动画时长为 0（减少动态效果时 token 归零）返回 false，由调用方直接移除。服务端重新给出同一节点时，morph 用新属性覆盖 data-state，animationend 因此不移除它；子元素冒泡上来的 animationend 不算。
export function startLeaving(node: HTMLElement) {
  if (node.dataset.state === 'leaving') return true
  if (node.style) node.style.height = (node.offsetHeight ?? 0) + 'px'
  node.dataset.state = 'leaving'
  if (typeof getComputedStyle !== 'function' || !(parseFloat(getComputedStyle(node).animationDuration) > 0)) return false
  node.addEventListener('animationend', function finish(event) {
    if (event.target !== node) return
    node.removeEventListener('animationend', finish)
    if (node.dataset.state === 'leaving') removeItem(node)
  })
  return true
}

/** morph 之前记下已在离场节点的动画进度，放回 DOM 会让 CSS 动画从头播放；还没离场时是 null。 */
export function leavingProgress(node: HTMLElement) {
  return node.dataset.state === 'leaving' ? Number(node.getAnimations()[0]?.currentTime) || 0 : null
}

/** 放回之后调用：已在离场的节点续上进度；第一次离场的节点从头播放。 */
export function resumeLeaving(node: HTMLElement, elapsed: number | null) {
  if (elapsed === null) return
  for (const animation of node.getAnimations()) animation.currentTime = elapsed
}

// 在 morph 之前调用，返回 morph 之后放回离场节点的函数。
export function holdLeaving(target: string, element: Element, html: string) {
  if (target !== NOTIFICATIONS) return () => {}
  const candidates = Array.from(element.querySelectorAll<HTMLElement>(LEAVING))
  const owned = Array.from(element.querySelectorAll<HTMLElement>(RUNTIME), (node) => ({ node, elapsed: leavingProgress(node) }))
  if (candidates.length === 0 && owned.length === 0) return syncStacks
  const kept: ReadonlySet<string | null> = keysIn(html)
  const held: Held[] = []
  const holding = new Set<Element>()
  for (const node of candidates) {
    if (kept.has(node.getAttribute('data-livecell-key')) || !node.parentElement) continue
    const parent = node.parentElement
    const after = anchor(node, kept, holding)
    const elapsed = leavingProgress(node)
    if (!startLeaving(node)) continue
    holding.add(node)
    held.push({ node, parent, after, elapsed })
  }
  // 全部标记离场之后再交接焦点，免得交给同一批里要走的另一条。
  for (const node of candidates) if (node.dataset.state === 'leaving') releaseFocus(node)
  const focused = typeof document === 'undefined' ? null : document.activeElement
  return () => {
    for (const { node, parent, after, elapsed } of held) {
      if (!node.isConnected && parent.isConnected) parent.insertBefore(node, after?.parentElement === parent ? after.nextElementSibling : parent.firstElementChild)
      resumeLeaving(node, elapsed)
    }
    const detached = owned.filter(({ node }) => !node.isConnected)
    if (detached.length && element.isConnected) {
      stackIn(element).append(...detached.map(({ node }) => node))
      for (const { node, elapsed } of detached) resumeLeaving(node, elapsed)
    }
    syncStacks()
    // runtime 自建的通知被 morph 摘下再放回时丢了焦点，补回去。
    if (focused && focused instanceof HTMLElement && detached.some(({ node }) => node.contains(focused))) focused.focus()
  }
}

function stackIn(area: Element, root?: Document) {
  const stack = typeof area.querySelector === 'function' ? area.querySelector<HTMLElement>(STACK) : null
  if (stack) return stack
  const created = (root ?? document).createElement('section')
  created.className = 'kxed-notifications'
  area.append(created)
  return created
}

/** runtime 自建通知挂进页面已有的通知栈，没有时在 engine 通知区（再没有时在 body）里建一个同 class 的栈。 */
export function notificationStack(root?: Document): Element | null {
  const doc = root ?? (typeof document !== 'undefined' ? document : null)
  const body = doc?.body
  if (!doc || !body) return null
  const area = typeof doc.getElementById === 'function' ? doc.getElementById('lc-' + NOTIFICATIONS) : null
  const stack = stackIn(area ?? body, doc)
  syncStackSoon(stack)
  return stack
}

/** 挂同 id 的新提示前收起旧的。先摘 id：离场动画期间按 id 只找得到现行那条。 */
export function replaceNotification(id: string) {
  const previous = document.getElementById(id)
  if (!previous) return
  previous.removeAttribute('id')
  dismissNotification(previous)
}

/** 收起 runtime 自建通知：与服务端删掉的通知同一段离场动画，时长为 0 时直接移除。 */
export function dismissNotification(node: HTMLElement) {
  const animated = startLeaving(node)
  releaseFocus(node)
  if (!animated) removeItem(node)
}
