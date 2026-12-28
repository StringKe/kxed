/** 当前显示的选项文字；没有标签元素时是 undefined，标签还空着时是空串，两者都当作没有文字。 */
export function readCustomSelectLabel(hidden: HTMLInputElement): string | undefined {
  if (typeof hidden.closest !== 'function') return undefined
  const panel = hidden.closest('.kxed-select-panel')
  return panel?.querySelector<HTMLElement>('[data-livecell-selected-label], [data-kxed-select-label]')?.textContent?.trim()
}

export function syncCustomSelectUi(hidden: HTMLInputElement, value: string, savedLabel?: string) {
  if (typeof hidden.closest !== 'function') return
  const panel = hidden.closest('.kxed-select-panel')
  if (!panel) return
  const selectedValues = hidden.dataset?.livecellValue === 'array' ? value.split(',').filter(Boolean) : [value]
  let resolvedLabel = savedLabel
  for (const option of Array.from(panel.querySelectorAll<HTMLElement>('[role="option"]'))) {
    const optVal = option.dataset?.kxedValue ?? option.getAttribute('data-value')
    if (optVal !== null && optVal !== undefined) {
      const matched = selectedValues.includes(optVal)
      option.setAttribute('aria-selected', String(matched))
      if (matched && !resolvedLabel) resolvedLabel = option.dataset?.kxedLabel || option.textContent?.trim() || undefined
    }
  }
  if (resolvedLabel) {
    const labelEl = panel.querySelector<HTMLElement>('[data-livecell-selected-label], [data-kxed-select-label]')
    if (labelEl) labelEl.textContent = resolvedLabel
  }
}
