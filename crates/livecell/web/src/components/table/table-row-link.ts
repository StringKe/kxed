const INTERACTIVE =
  'a,button,input,select,textarea,label,summary,[role="button"],[role="link"],[role="checkbox"],[role="menuitem"],[role="switch"],[role="option"],[role="combobox"],[role="dialog"],.kxed-menu-panel,.kxed-overlay-panel,.kxed-modal,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"],[data-kxed-copy],[data-livecell-copy],[data-livecell-click],[data-livecell-update],[data-livecell-navigate]'

export function isInteractiveTarget(target: EventTarget | null, row: Element) {
  if (!(target instanceof Element)) return false
  const hit = target.closest(INTERACTIVE)
  return hit !== null && row.contains(hit)
}

// 带控件的格子、展开格与操作格整格不算点击区：点偏一点就离开列表，比没点中更糟。与 fly-table-ux.css 里给手型的选择器一致。
const CELL = ':is(td, th).kxed-table-cell:not(.kxed-table-expand-cell, :has(input, select, textarea, [role="combobox"], [role="switch"], .kxed-action-select, > .kxed-table-row-actions))'

const ROW_SELECT = ':scope > td > input[data-kxed-row-select]'

function clickedRow(target: Element) {
  const row = target.closest(CELL)?.closest('tr')
  return row && !isInteractiveTarget(target, row) ? row : null
}

/** 点在行内非交互区域时返回这一行标题列里的记录链接或动作，没有就返回 null。 */
export function rowLinkFor(target: Element) {
  const row = clickedRow(target)
  const link = row?.querySelector<HTMLElement>('[data-kxed-row-link]')
  return link?.closest('tr') === row ? link : null
}

/** 表里已有勾选行时，点在行内非交互区域返回这一行的选择框，否则返回 null。 */
export function rowSelectorFor(target: Element) {
  const row = clickedRow(target)
  const table = row?.closest('table')
  // 服务端标记管 DOM 里看不到的选中项（收起的子行、别的页），DOM 查询管刚勾上、服务端还没回写的。
  const selecting = table?.matches('[data-kxed-has-selection]') === true || table?.querySelector(':scope > tbody > tr > td > input[data-kxed-row-select]:is(:checked, [data-livecell-indeterminate])')
  return row && selecting ? row.querySelector<HTMLInputElement>(ROW_SELECT) : null
}
