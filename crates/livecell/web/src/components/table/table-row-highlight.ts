import type { KxedPlugin } from '#runtime/behavior/contract'
import { isInteractiveTarget, rowLinkFor, rowSelectorFor } from './table-row-link'

const HIGHLIGHT_ATTR = 'data-kxed-highlighted'
const HIGHLIGHT_CLASS = 'kxed-table-row-highlighted'
// 点别处才收起的浮层；悬停打开的提示与预览卡片不算，指针停在格子上时它们本来就开着。
const OPEN_POPUP = '[data-kxed-floating="true"]:not([role="tooltip"], .kxed-hover-card-panel)'
const EDITABLE = 'input,textarea,select,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"]'
const OPEN_OVERLAY = '.kxed-modal:not([x-cloak], .kxed-modal-leave, [hidden]), .kxed-drawer:not([x-cloak], .kxed-drawer-leave, [hidden]), [role="dialog"][aria-modal="true"]:not([hidden])'

/** 有浮层或模态层开着时，Escape 归它们。 */
export function hasOpenOverlay() {
  return document.querySelector(OPEN_POPUP) !== null || Array.from(document.querySelectorAll(OPEN_OVERLAY)).some(isVisibleOverlay)
}

/** 摘掉 root 内的浮层与模态层节点（含打开的气泡与菜单）。 */
export function removeOverlays(root: Element) {
  for (const node of root.querySelectorAll(OPEN_POPUP + ', .kxed-modal, .kxed-drawer')) node.remove()
}

export function rowKeyOf(row: Element) {
  const key = row.getAttribute('data-row-key') || row.getAttribute('data-livecell-key')
  return key && key.length > 0 ? key : null
}

function tableKeyOf(table: Element) {
  return table.id || table.getAttribute('data-row-table') || table.getAttribute('data-livecell-key') || table.closest('[data-livecell-key]')?.getAttribute('data-livecell-key') || null
}

function isRowHighlightDisabled(table: Element) {
  return table.getAttribute('data-kxed-row-highlight') === 'false' || table.closest('[data-kxed-row-highlight="false"]') !== null
}

export function hasTextSelection() {
  if (typeof window === 'undefined' || typeof window.getSelection !== 'function') return false
  const text = window.getSelection()?.toString()
  return typeof text === 'string' && text.length > 0
}

// 帮助弹窗与抽屉收起时隐藏的是外层，面板自己的 display 不是 none，要连祖先一起看。
function isVisibleOverlay(element: Element) {
  return !element.closest('[hidden],[inert]') && element.checkVisibility({ visibilityProperty: true })
}

// window.open 要在用户手势里同步调用；features 沿用链接的 rel，外部地址不带来源页。
function openRowLink(target: Element) {
  const link = rowLinkFor(target)
  if (link instanceof HTMLAnchorElement) window.open(link.href, '_blank', link.rel || 'noopener')
}

function setRowHighlight(row: Element, active: boolean) {
  if (active) {
    row.setAttribute(HIGHLIGHT_ATTR, 'true')
    row.classList.add(HIGHLIGHT_CLASS)
  } else {
    row.removeAttribute(HIGHLIGHT_ATTR)
    row.classList.remove(HIGHLIGHT_CLASS)
  }
}

// 点行内非交互区域：表里已有勾选行时切换这一行的勾选；否则有记录链接的行触发标题列那一个链接或动作，键盘与读屏因此只有一个入口；没有的行切换高亮。
// 表行点击高亮：按 data-row-key（回退 data-livecell-key）跨 Livecell/Alpine DOM Morph 保持高亮，Esc 清除，不干扰行内交互控件。
export const tableRowHighlightPlugin: KxedPlugin = {
  name: 'kxed:table-row-highlight',
  setup(kxed) {
    const byElement = new WeakMap<Element, string>()
    const byKey = new Map<string, string>()

    const remember = (table: Element, rowKey: string | null) => {
      const tKey = tableKeyOf(table)
      if (rowKey) {
        byElement.set(table, rowKey)
        if (tKey) byKey.set(tKey, rowKey)
      } else {
        byElement.delete(table)
        if (tKey) byKey.delete(tKey)
      }
    }

    const recalledKey = (table: Element) => {
      const direct = byElement.get(table)
      if (direct) return direct
      const tKey = tableKeyOf(table)
      return tKey ? (byKey.get(tKey) ?? null) : null
    }

    const applyTable = (table: Element, activeKey: string | null) => {
      const rows = table.querySelectorAll('tbody tr.kxed-table-row, tbody tr[data-row-key], tbody tr[data-livecell-key]')
      for (let index = 0; index < rows.length; index += 1) {
        const row = rows[index]
        const key = rowKeyOf(row)
        setRowHighlight(row, activeKey !== null && key === activeKey)
      }
    }

    const restore = (scope: ParentNode) => {
      const tables: Element[] = []
      if (scope instanceof Element && scope.matches('table')) tables.push(scope)
      scope.querySelectorAll('table').forEach((table) => tables.push(table))
      for (const table of tables) {
        if (isRowHighlightDisabled(table)) continue
        const key = recalledKey(table)
        if (!key) continue
        byElement.set(table, key)
        applyTable(table, key)
      }
    }

    const clearAll = () => {
      byKey.clear()
      const highlighted = document.querySelectorAll(`tr[${HIGHLIGHT_ATTR}="true"], tr.${HIGHLIGHT_CLASS}`)
      for (let index = 0; index < highlighted.length; index += 1) {
        const row = highlighted[index]
        const table = row.closest('table')
        if (table) byElement.delete(table)
        setRowHighlight(row, false)
      }
    }

    // 浮层在 click 冒泡期间就收起了，要在按下时记住它开着：这一下只是收起浮层，不进详情。
    let dismissing = false
    const onPointerDown = () => {
      dismissing = document.querySelector(OPEN_POPUP) !== null
    }

    const onClick = (event: MouseEvent) => {
      if (event.defaultPrevented || event.button !== 0 || event.shiftKey || event.altKey) return
      if (!(event.target instanceof Element)) return
      if (event.metaKey || event.ctrlKey) {
        if (!dismissing && !hasTextSelection()) openRowLink(event.target)
        return
      }
      // 选择框用 click()，发出的事件与用户点它相同，批量操作条与全选框跟着更新。
      const control = rowSelectorFor(event.target) ?? rowLinkFor(event.target)
      if (control) {
        if (!dismissing && !hasTextSelection()) control.click()
        return
      }
      const row = event.target.closest('tbody tr.kxed-table-row, tbody tr[data-row-key], tbody tr[data-livecell-key]')
      if (!row) return
      const table = row.closest('table')
      if (!table || isRowHighlightDisabled(table)) return
      if (isInteractiveTarget(event.target, row) || hasTextSelection()) return
      const key = rowKeyOf(row)
      if (!key) return
      const current = recalledKey(table)
      const next = current === key ? null : key
      remember(table, next)
      applyTable(table, next)
    }

    const onAuxClick = (event: MouseEvent) => {
      if (!event.defaultPrevented && event.button === 1 && event.target instanceof Element) openRowLink(event.target)
    }

    const onMouseDown = (event: MouseEvent) => {
      // 不挡默认行为的话，Windows 上中键按下会进入自动滚屏。
      if (event.button === 1 && event.target instanceof Element && rowLinkFor(event.target) instanceof HTMLAnchorElement) event.preventDefault()
    }

    const onKeydown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return
      if (event.target instanceof Element && event.target.closest(EDITABLE)) return
      if (Array.from(document.querySelectorAll(OPEN_OVERLAY)).some(isVisibleOverlay)) return
      if (byKey.size === 0 && !document.querySelector(`tr[${HIGHLIGHT_ATTR}="true"], tr.${HIGHLIGHT_CLASS}`)) return
      clearAll()
    }

    const lifetime = new AbortController()
    const { signal } = lifetime
    document.addEventListener('pointerdown', onPointerDown, { capture: true, signal })
    document.addEventListener('click', onClick, { signal })
    document.addEventListener('auxclick', onAuxClick, { signal })
    document.addEventListener('mousedown', onMouseDown, { signal })
    window.addEventListener('keydown', onKeydown, { signal })
    const disposers = [kxed.hook('morph.updated', (detail) => restore((detail as { element?: Element } | undefined)?.element ?? document)), kxed.hook('page.changed', () => clearAll())]

    return () => {
      lifetime.abort()
      for (const dispose of disposers) dispose()
      clearAll()
    }
  },
}
