const INTERACTIVE =
  'a,button,input,select,textarea,label,summary,[role="button"],[role="link"],[role="checkbox"],[role="menuitem"],[role="switch"],[role="option"],[role="combobox"],[role="dialog"],.kxed-menu-panel,.kxed-overlay-panel,.kxed-modal,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"],[data-kxed-copy],[data-livecell-copy],[data-livecell-click],[data-livecell-update],[data-livecell-navigate]'

export function isInteractiveTarget(target: EventTarget | null, row: Element): boolean {
  if (!(target instanceof Element)) return false
  const hit = target.closest(INTERACTIVE)
  return hit !== null && row.contains(hit)
}

// 带控件的格子、展开格与操作格整格不算点击区：点偏一点就离开列表，比没点中更糟。与 fly-table-ux.css 里给手型的选择器一致。
const CELL = 'td.kxed-table-cell:not(.kxed-table-expand-cell, :has(input, select, textarea, [role="combobox"], [role="switch"], .kxed-action-select, > .kxed-table-row-actions))'

/** 点在行内非交互区域时返回这一行标题列里的记录链接或动作，没有就返回 null。 */
export function rowLinkFor(target: Element): HTMLElement | null {
  const row = target.closest(CELL)?.closest('tr')
  if (!row || isInteractiveTarget(target, row)) return null
  const link = row.querySelector<HTMLElement>('[data-kxed-row-link]')
  return link?.closest('tr') === row ? link : null
}
