import { keepsClientOpen } from './deferred-fields'
import { clearDirtyFields, ensureFormDirtyTracking, formIdentityChanged, isControlUnconfirmed } from './form-dirty'
import { atomicMoveNode, COMMENT_NODE, ELEMENT_NODE, ensureGlobalImeTracking, isClearedCloak, isClientFloatingState, isClientOpenState, isClientOwnedAttr, isFormControl, isIllegalFileInputValue, isSafeAttrName, isSafeUrl, isUrlAttr, parseHtmlFragment, TEXT_NODE, withLiveTransitionClasses } from './patch-guards'

export interface DomPatchOptions {
  key?: (element: Element) => string | null
  updating?: (from: Node, to: Node, skip: () => void, skipChildren: () => void) => void
  added?: (node: Node) => void
}

function defaultElementKey(el: Element): string | null {
  return el.getAttribute('data-kx-key') || el.getAttribute('data-livecell-key') || el.getAttribute('data-livecell-id') || el.id || null
}

function isProtectedLiveControl(el: Element): boolean {
  return isControlUnconfirmed(el)
}

function collectAlpineManagedAttrs(el: Element): Set<string> | null {
  let managed: Set<string> | null = null
  for (const name of el.getAttributeNames()) {
    let target: string | null = null
    if (name === 'x-show') target = 'style'
    else if (name.startsWith('x-bind:')) target = name.slice(7).split('.')[0]
    else if (name.startsWith(':') && name.length > 1) target = name.slice(1).split('.')[0]
    if (target) {
      if (!managed) managed = new Set()
      managed.add(target)
    }
  }
  return managed
}

function syncAttributes(from: Element, to: Element) {
  const toNames = new Set(to.getAttributeNames())
  const alpineManaged = collectAlpineManagedAttrs(from)
  const formProtected = isProtectedLiveControl(from)
  for (const name of from.getAttributeNames()) {
    if (formProtected && (name === 'value' || name === 'checked' || name === 'selected')) continue
    if (isClientOpenState(from, name) || keepsClientOpen(from, name) || isClientFloatingState(name) || isClientOwnedAttr(name)) continue
    if (!toNames.has(name) && !(alpineManaged && alpineManaged.has(name))) from.removeAttribute(name)
  }
  for (const name of toNames) {
    if (formProtected && name === 'checked') continue
    if (!isSafeAttrName(name) || keepsClientOpen(from, name)) continue
    if (isClientOwnedAttr(name) && from.hasAttribute(name)) continue
    if (isClearedCloak(from, name)) continue
    if (alpineManaged && alpineManaged.has(name)) continue
    const raw = to.getAttribute(name) ?? ''
    const nextVal = name === 'class' ? withLiveTransitionClasses(from, raw) : raw
    if (isUrlAttr(from, name) && !isSafeUrl(nextVal)) continue
    if (isIllegalFileInputValue(from, name, nextVal)) continue
    if (name === 'value' && isFormControl(from)) {
      if (formProtected) continue
      if (from.tagName === 'INPUT') (from as HTMLInputElement).defaultValue = nextVal
      if (from.value !== nextVal) from.value = nextVal
    }
    if (from.getAttribute(name) !== nextVal) from.setAttribute(name, nextVal)
  }
  if (from.tagName === 'INPUT' && !formProtected) {
    const input = from as HTMLInputElement
    if (input.type === 'checkbox' || input.type === 'radio') {
      const checked = to.hasAttribute('checked')
      input.defaultChecked = checked
      if (input.checked !== checked) input.checked = checked
    } else if (!to.hasAttribute('value') && input.value !== '') {
      input.value = ''
    }
  } else if (from.tagName === 'TEXTAREA' && !formProtected) {
    const area = from as HTMLTextAreaElement
    const nextText = to.textContent ?? ''
    area.defaultValue = nextText
    if (area.value !== nextText) area.value = nextText
  } else if (from.tagName === 'OPTION' && !formProtected) {
    const opt = from as HTMLOptionElement
    const selected = to.hasAttribute('selected')
    opt.defaultSelected = selected
    if (opt.selected !== selected) opt.selected = selected
  }
}

// Alpine 不支持在存活元素上换组件：旧组件的 $watch 与子指令会留在新作用域里求值，所以组件名不同就整节点替换。
// 对象字面量作用域没有 init 与 $watch，按同一种组件原地 morph，保住 {active:N} 这类随回写变化的状态。
function alpineComponent(el: Element): string | null {
  const data = el.getAttribute('x-data')
  if (data === null) return null
  return /^\s*([A-Za-z_$][\w$]*)\s*\(/.exec(data)?.[1] ?? '{}'
}

function patchElement(from: Element, to: Element, opts: DomPatchOptions): Element {
  const keyFn = opts.key || defaultElementKey
  const fromKey = keyFn(from)
  const toKey = keyFn(to)
  if (from.tagName !== to.tagName || from.namespaceURI !== to.namespaceURI || fromKey !== toKey || alpineComponent(from) !== alpineComponent(to)) {
    if (from.tagName === 'FORM') clearDirtyFields(from)
    from.replaceWith(to)
    opts.added?.(to)
    return to
  }
  if (formIdentityChanged(from, to)) clearDirtyFields(from)
  let skipped = false
  let skippedChildren = false
  opts.updating?.(
    from,
    to,
    () => {
      skipped = true
    },
    () => {
      skippedChildren = true
    },
  )
  if (skipped) return from
  syncAttributes(from, to)
  if (!skippedChildren && !from.hasAttribute('x-text') && !from.hasAttribute('x-html')) {
    if (from.tagName === 'TEXTAREA' && isProtectedLiveControl(from)) return from
    if (from.tagName === 'TEMPLATE' && to.tagName === 'TEMPLATE') {
      const fromTpl = from as HTMLTemplateElement
      const toTpl = to as HTMLTemplateElement
      if (fromTpl.content && toTpl.content) patchChildren(fromTpl.content, toTpl.content, opts)
    } else {
      patchChildren(from, to, opts)
    }
  }
  return from
}

function patchChildren(fromParent: ParentNode, toParent: ParentNode, opts: DomPatchOptions) {
  const keyFn = opts.key || defaultElementKey
  const keyedExisting = new Map<string, Element>()
  for (let child = fromParent.firstChild; child; child = child.nextSibling) {
    if (child.nodeType === ELEMENT_NODE) {
      const k = keyFn(child as Element)
      if (k !== null && !keyedExisting.has(k)) keyedExisting.set(k, child as Element)
    }
  }

  let cursor: Node | null = fromParent.firstChild
  const toNodes = Array.from(toParent.childNodes)

  for (const toChild of toNodes) {
    if (toChild.nodeType === ELEMENT_NODE) {
      const toEl = toChild as Element
      const k = keyFn(toEl)
      if (k !== null) {
        const match = keyedExisting.get(k)
        if (match) {
          keyedExisting.delete(k)
          if (match === cursor) cursor = cursor.nextSibling
          else atomicMoveNode(fromParent, match, cursor)
          patchElement(match, toEl, opts)
          continue
        }
        fromParent.insertBefore(toEl, cursor)
        opts.added?.(toEl)
        continue
      }

      let match: Element | null = null
      if (cursor && cursor.nodeType === ELEMENT_NODE && (cursor as Element).tagName === toEl.tagName && keyFn(cursor as Element) === null) {
        match = cursor as Element
        cursor = cursor.nextSibling
      } else {
        for (let scan = cursor?.nextSibling || null; scan; scan = scan.nextSibling) {
          if (scan.nodeType === ELEMENT_NODE && (scan as Element).tagName === toEl.tagName && keyFn(scan as Element) === null) {
            match = scan as Element
            atomicMoveNode(fromParent, match, cursor)
            break
          }
        }
      }
      if (match) patchElement(match, toEl, opts)
      else {
        fromParent.insertBefore(toEl, cursor)
        opts.added?.(toEl)
      }
    } else if (toChild.nodeType === TEXT_NODE || toChild.nodeType === COMMENT_NODE) {
      if (cursor && cursor.nodeType === toChild.nodeType) {
        const nextVal = (toChild as CharacterData).data
        if ((cursor as CharacterData).data !== nextVal) (cursor as CharacterData).data = nextVal
        cursor = cursor.nextSibling
      } else {
        fromParent.insertBefore(toChild, cursor)
      }
    }
  }

  while (cursor) {
    const next = cursor.nextSibling
    fromParent.removeChild(cursor)
    cursor = next
  }
}

export function patchDomTree(from: Element, html: string, options: DomPatchOptions = {}): Element {
  ensureGlobalImeTracking()
  ensureFormDirtyTracking()
  const frag = parseHtmlFragment(html, from.parentNode)
  const to = frag.firstElementChild
  if (!to) return from
  return patchElement(from, to, options)
}
