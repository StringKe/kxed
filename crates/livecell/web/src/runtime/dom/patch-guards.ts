import { restoreTopLayer } from './top-layer'

export const ELEMENT_NODE = 1
export const TEXT_NODE = 3
export const COMMENT_NODE = 8

const SVG_NS = 'http://www.w3.org/2000/svg'
const MATH_NS = 'http://www.w3.org/1998/Math/MathML'
const FORM_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT'])
const URL_ATTRS = new Set(['href', 'src', 'action', 'formaction', 'xlink:href', 'poster'])
const SAFE_ATTR_NAME_RE = /^[a-zA-Z_:@][a-zA-Z0-9_.:@-]*$/
const SAFE_DATA_IMAGE_RE = /^data:image\/(?:png|jpe?g|gif|webp|avif);base64,[a-zA-Z0-9+/=\s]+$/i
const UNSAFE_BOOL_PROPS = new Set(['__proto__', 'constructor', 'prototype', 'innerHTML', 'outerHTML'])

const globalComposing = new WeakSet<Element>()
let globalImeHooked = false

export function ensureGlobalImeTracking() {
  if (globalImeHooked || typeof document === 'undefined' || typeof document.addEventListener !== 'function') return
  globalImeHooked = true
  document.addEventListener(
    'compositionstart',
    (event) => {
      if (isFormControl(event.target as Node | null)) globalComposing.add(event.target as Element)
    },
    true,
  )
  document.addEventListener(
    'compositionend',
    (event) => {
      if (isFormControl(event.target as Node | null)) globalComposing.delete(event.target as Element)
    },
    true,
  )
}

export function isGlobalComposing(el: Element) {
  return globalComposing.has(el)
}

const SVG_ANIMATION_URL_ATTRS = new Set(['values', 'to', 'from'])

// `<object data>` 与 SVG 动画的 values/to/from 也能装载或写入 URL，只在这些元素上按 URL 校验，避免误伤其他元素上同名的普通属性。
export function isUrlAttr(el: Element, name: string) {
  const lower = name.toLowerCase()
  if (URL_ATTRS.has(lower)) return true
  if (lower === 'data') return el.tagName === 'OBJECT'
  return SVG_ANIMATION_URL_ATTRS.has(lower) && el.namespaceURI === SVG_NS && /^(animate|set)/.test(el.localName)
}

export function isSafeAttrName(name: string) {
  if (!name || !SAFE_ATTR_NAME_RE.test(name)) return false
  const lower = name.toLowerCase()
  return !lower.startsWith('on') && lower !== 'srcdoc'
}

export function isSafeBoolProp(prop: string) {
  return isSafeAttrName(prop) && !UNSAFE_BOOL_PROPS.has(prop)
}

export function isSafeUrl(url: string) {
  let cleaned = ''
  for (let i = 0; i < url.length; i += 1) {
    const code = url.charCodeAt(i)
    if (code > 0x20 && code !== 0x7f) cleaned += url[i]
  }
  if (!cleaned || cleaned.startsWith('/') || cleaned.startsWith('#') || cleaned.startsWith('?') || cleaned.startsWith('./') || cleaned.startsWith('../')) return true
  const colon = cleaned.indexOf(':')
  if (colon === -1) return true
  const scheme = cleaned.slice(0, colon).toLowerCase()
  if (scheme === 'http' || scheme === 'https' || scheme === 'mailto' || scheme === 'tel' || scheme === 'blob') return true
  if (scheme === 'data') return SAFE_DATA_IMAGE_RE.test(cleaned)
  return false
}

export function checkTemplateId(id?: number | string | null) {
  if (id == null) return null
  if (typeof id === 'string') return id
  if (typeof id === 'number' && Number.isSafeInteger(id) && id >= 0 && id <= 0xffffffff) return id
  throw new RangeError('Invalid templateId (must be u32 or string): ' + String(id))
}

export function isFormControl(node?: Node | null): node is HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement {
  return node?.nodeType === ELEMENT_NODE && FORM_TAGS.has((node as Element).tagName)
}

/** 表格的列设置与筛选面板、图表的数据表。写成 `:is()`，调用方后接的 `[open]` 才对每一种都生效。 */
export const CLIENT_DETAILS = ':is(details.kxed-table-column-toggle, details.kxed-table-filter-panel, details.kxed-chart-data)'

// 这几种折叠的开合只存在于浏览器：服务端从不渲染 open，勾选或下钻后的重绘不能把用户刚展开的内容收起。
export function isClientOpenState(el: Element, attrName: string) {
  return attrName === 'open' && el.matches(CLIENT_DETAILS)
}

// 浮层定位属性只由 runtime floating 写入，与它写的内联坐标成对；morph 只删属性会让面板退回 CSS 绝对定位却留着坐标，跳离触发键。
// 没在浮动的元素上的 popover 是服务端写的，照常同步。
const CLIENT_FLOATING_ATTRS = new Set(['data-kxed-floating', 'data-kxed-staging', 'data-kxed-placement', 'data-kxed-align', 'data-kxed-width-locked', 'popover'])

export function isClientFloatingState(el: Element, attrName: string) {
  return CLIENT_FLOATING_ATTRS.has(attrName) && el.hasAttribute('data-kxed-floating')
}

// 日期范围的选择阶段、当前显示月份、表格单元格焦点与表格滚动区的焦点来源只由浏览器改写；服务端 HTML 没有或只带初始值，morph 照抄会让选了一半的范围回到初始状态。
const CLIENT_OWNED_ATTRS = new Set(['data-kxed-range-phase', 'data-kxed-range-month', 'data-kxed-cell-focused', 'data-kxed-pointer-focus'])

export function isClientOwnedAttr(attrName: string) {
  return CLIENT_OWNED_ATTRS.has(attrName)
}

/** 换页或焦点丢失后由 runtime 聚焦的标题与区域：tabindex 是浏览器补的，morph 照服务端摘掉它，焦点又会丢到 body。 */
export const FOCUS_ANCHOR = 'data-kxed-focus-anchor'

export function isClientFocusAnchor(el: Element, attrName: string) {
  return attrName === FOCUS_ANCHOR || (attrName === 'tabindex' && el.hasAttribute(FOCUS_ANCHOR))
}

// Alpine 初始化后去掉 x-cloak，服务端 HTML 却每次都带着。morph 补回去会让元素整块隐藏到 Alpine 下一个微任务再清掉为止，期间一次强制排版就让文档变矮、滚动位置被收回顶部。不在文档里的节点（template 内容）还没初始化，照常保留。
export function isClearedCloak(el: Element, attrName: string) {
  return attrName === 'x-cloak' && el.isConnected && !el.hasAttribute(attrName)
}

// Alpine 进出场期间挂上的 x-transition class 只在浏览器里；morph 照服务端覆盖 class 会掐断淡出，面板闪回不透明后突然消失。
export function withLiveTransitionClasses(el: Element, nextClass: string) {
  const next = new Set(nextClass.split(/\s+/).filter(Boolean))
  let changed = false
  for (const name of el.getAttributeNames()) {
    if (!name.startsWith('x-transition:')) continue
    for (const cls of (el.getAttribute(name) ?? '').split(/\s+/)) {
      if (cls && el.classList.contains(cls) && !next.has(cls)) {
        next.add(cls)
        changed = true
      }
    }
  }
  return changed ? [...next].join(' ') : nextClass
}

export function isIllegalFileInputValue(el: Element, attrName: string, value: string) {
  return attrName.toLowerCase() === 'value' && el.tagName === 'INPUT' && (el as HTMLInputElement).type === 'file' && value !== ''
}

export function parseHtmlFragment(html: string, contextParent?: Node | null) {
  const source = html || ''
  if (contextParent?.nodeType === ELEMENT_NODE) {
    const parentEl = contextParent as Element
    const ns = parentEl.namespaceURI
    if ((ns === SVG_NS && parentEl.localName.toLowerCase() !== 'foreignobject') || ns === MATH_NS) {
      const container = document.createElementNS(ns, parentEl.localName || (ns === SVG_NS ? 'svg' : 'math'))
      container.innerHTML = source
      const frag = document.createDocumentFragment()
      while (container.firstChild) frag.appendChild(container.firstChild)
      return frag
    }
  }
  const tpl = document.createElement('template')
  tpl.innerHTML = source
  return tpl.content
}

export function encodeKeyComment(key: string) {
  let out = ''
  let last = 0
  for (let i = 0; i < key.length; i += 1) {
    const code = key.charCodeAt(i)
    if (code < 0x20 || code === 0x7f || code === 0x25 || code === 0x2d || code === 0x3c || code === 0x3e) {
      if (last < i) out += key.slice(last, i)
      out += '%' + code.toString(16).toUpperCase().padStart(2, '0')
      last = i + 1
    }
  }
  return last === 0 ? key : out + key.slice(last)
}

export function decodeKeyComment(raw: string) {
  if (!raw.includes('%')) return raw
  try {
    return decodeURIComponent(raw)
  } catch {
    return raw
  }
}

export function atomicMoveNode(parent: Node, node: Node, before: Node | null) {
  const active = document.activeElement
  const hadFocus = Boolean(active && (node === active || (node instanceof Element && node.contains(active))))
  let selStart: number | null = null
  let selEnd: number | null = null
  if (hadFocus && active && 'selectionStart' in active) {
    try {
      selStart = (active as HTMLInputElement).selectionStart
      selEnd = (active as HTMLInputElement).selectionEnd
    } catch {
      // ignore non-selectable input types
    }
  }
  const maybeMoveBefore = (parent as Element & { moveBefore?: (n: Node, ref: Node | null) => void }).moveBefore
  const doMove = () => {
    if (node.nodeType === ELEMENT_NODE && typeof maybeMoveBefore === 'function') {
      try {
        maybeMoveBefore.call(parent, node, before)
      } catch {
        parent.insertBefore(node, before)
      }
    } else {
      parent.insertBefore(node, before)
    }
  }
  const alpine = typeof window !== 'undefined' ? window.Alpine : undefined
  if (typeof alpine?.mutateDom === 'function') alpine.mutateDom(doMove)
  else doMove()
  if (hadFocus && active && document.activeElement !== active && typeof (active as HTMLElement).focus === 'function') {
    // 普通插入会关掉节点里的浮层，日历这类面板随之隐藏，里面的控件要等浮层补开才接得住焦点。
    restoreTopLayer()
    ;(active as HTMLElement).focus({ preventScroll: true })
    if (selStart !== null && selEnd !== null && typeof (active as HTMLInputElement).setSelectionRange === 'function') {
      try {
        ;(active as HTMLInputElement).setSelectionRange(selStart, selEnd)
      } catch {
        // ignore non-selectable input types
      }
    }
  }
}
