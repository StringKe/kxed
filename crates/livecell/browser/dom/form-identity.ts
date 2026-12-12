import { COMMENT_NODE, decodeKeyComment } from './patch-guards'

const FORM_EXPLICIT_ID_ATTRS = ['id', 'data-livecell-form', 'name']
const FORM_IDENTITY_ATTRS = ['action', 'data-livecell-record', 'data-livecell-params', 'data-livecell-metadata', 'data-livecell-submit']
const ROW_IDENTITY_ATTRS = ['data-kx-key', 'data-livecell-key', 'data-livecell-record']

export function formIdentityChanged(from: Element, to: Element): boolean {
  if (from.tagName !== 'FORM' || to.tagName !== 'FORM') return false
  for (const attr of FORM_EXPLICIT_ID_ATTRS) {
    if ((from.getAttribute(attr) ?? '') !== (to.getAttribute(attr) ?? '')) return true
  }
  for (const attr of FORM_IDENTITY_ATTRS) {
    if ((from.getAttribute(attr) ?? '') !== (to.getAttribute(attr) ?? '')) return true
  }
  return false
}

function formBaseIdentity(form: Element): string {
  return FORM_IDENTITY_ATTRS.map((attr) => `${attr}=${form.getAttribute(attr) ?? ''}`).join('|')
}

function formExplicitIdentity(form: Element): string {
  const parts = FORM_EXPLICIT_ID_ATTRS.map((attr) => form.getAttribute(attr) ?? '')
  return parts.some(Boolean) ? parts.join('\x1f') : ''
}

function anonymousFormOrdinal(form: Element, base: string, contextRoot?: ParentNode): number {
  const searchRoot = contextRoot && typeof (contextRoot as Element).contains === 'function' && (contextRoot as Element).contains(form) ? contextRoot : form.ownerDocument || contextRoot
  if (!searchRoot || typeof (searchRoot as Element).querySelectorAll !== 'function') return -1
  let index = 0
  for (const candidate of (searchRoot as Element).querySelectorAll('form')) {
    if (formExplicitIdentity(candidate)) continue
    if (formBaseIdentity(candidate) !== base) continue
    if (candidate === form) return index
    index += 1
  }
  return -1
}

export function formIdentityKey(control: Element, contextRoot?: ParentNode): string {
  const form = typeof control.closest === 'function' ? control.closest('form') : null
  if (!form) return ''
  const base = formBaseIdentity(form)
  const explicit = formExplicitIdentity(form)
  if (explicit) return `id:${explicit}|${base}`
  return `pos:${anonymousFormOrdinal(form, base, contextRoot)}|${base}`
}

function enclosingKeyComment(node: Node): string | null {
  let depth = 0
  for (let prev = node.previousSibling; prev; prev = prev.previousSibling) {
    if (prev.nodeType !== COMMENT_NODE) continue
    const data = (prev as Comment).data
    if (data.startsWith('/kx:k:')) depth += 1
    else if (data.startsWith('kx:k:')) {
      if (depth === 0) return decodeKeyComment(data.slice(5))
      depth -= 1
    } else if (data.startsWith('kx:b:')) {
      return null
    }
  }
  return null
}

export function rowIdentityKey(control: Element, contextRoot?: ParentNode): string {
  const parts: string[] = []
  let cur: Element | null = control
  while (cur && cur !== contextRoot) {
    if (cur.tagName !== 'FORM' && typeof cur.getAttribute === 'function') {
      for (const attr of ROW_IDENTITY_ATTRS) {
        const val = cur.getAttribute(attr)
        if (val !== null && val !== '') parts.push(`${attr}=${val}`)
      }
    }
    const commentKey = enclosingKeyComment(cur)
    if (commentKey !== null) parts.push(`kx:k=${commentKey}`)
    cur = cur.parentElement
  }
  return parts.join('\x1f')
}

export function controlMatchKey(formIdentity: string, rowIdentity: string, path: string, tagName: string, inputType: string, optionValue: string): string {
  const discriminator = inputType === 'radio' || inputType === 'checkbox' ? optionValue : ''
  return `${formIdentity}\0${rowIdentity}\0${path}\0${tagName}\0${inputType}\0${discriminator}`
}
