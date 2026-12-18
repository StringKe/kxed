import { closeButton } from '../dom/close-button'
import { FIELD_PREFIX } from '../dom/field-path'

const HIDDEN_SELECT_INPUT = 'input[type="hidden"][data-livecell-model], input[type="hidden"][data-livecell-bind], input[type="hidden"][data-kxed-select-input]'
const REMOVE_TAG_SELECTOR = '[data-kxed-select-remove-tag]'

export function selectHiddenInput(root: Element): HTMLInputElement | null {
  if (typeof root.querySelectorAll !== 'function') return null
  for (const input of Array.from(root.querySelectorAll<HTMLInputElement>(HIDDEN_SELECT_INPUT))) {
    if (input.closest('.kxed-select-panel') === root) return input
  }
  return null
}

export function selectFieldPath(input: HTMLInputElement | null): string | null {
  if (!input) return null
  const marker = input.dataset?.livecellModel || input.dataset?.livecellBind || ''
  return marker.startsWith(FIELD_PREFIX) ? marker.slice(FIELD_PREFIX.length) : null
}

export function readSelectPlaceholder(root: Element): string {
  const fromAttr = (root as HTMLElement).dataset?.kxedPlaceholder
  if (fromAttr) return fromAttr
  const placeholderEl = root.querySelector<HTMLElement>('.kxed-tree-select-placeholder')
  if (placeholderEl?.textContent?.trim()) return placeholderEl.textContent.trim()
  const emptyOption = root.querySelector<HTMLElement>('.kxed-select-option-empty')
  const fromEmpty = emptyOption?.dataset?.livecellLabel || emptyOption?.textContent?.trim()
  return fromEmpty || ''
}

function isMultipleSelect(root: Element, input: HTMLInputElement | null): boolean {
  return input?.dataset?.livecellValue === 'array' || root.hasAttribute('data-kxed-select-multiple') || root.querySelector(REMOVE_TAG_SELECTOR) !== null
}

function normalizeSelectedValues(rawValue: unknown, multiple: boolean, separator: string): string[] {
  if (multiple) {
    if (Array.isArray(rawValue)) return rawValue.map((item) => (item === null || item === undefined ? '' : String(item))).filter((item) => item !== '')
    if (typeof rawValue === 'string') return rawValue ? rawValue.split(separator).filter(Boolean) : []
    if (rawValue === null || rawValue === undefined) return []
    const text = String(rawValue)
    return text ? [text] : []
  }
  const single = rawValue === null || rawValue === undefined ? '' : Array.isArray(rawValue) ? String(rawValue[0] ?? '') : String(rawValue)
  return single ? [single] : []
}

function optionValue(option: HTMLElement): string | null {
  if (option.dataset?.kxedValue !== undefined) return option.dataset.kxedValue
  const attr = option.getAttribute('data-value')
  if (attr !== null) return attr
  return null
}

function optionLabel(option: HTMLElement): string {
  return option.dataset?.kxedLabel || option.dataset?.livecellLabel || (option.textContent || '').trim()
}

function setPlaceholderContent(container: HTMLElement, placeholder: string) {
  container.textContent = ''
  if (!placeholder || typeof document === 'undefined' || typeof document.createElement !== 'function') return
  const span = document.createElement('span')
  span.className = 'kxed-tree-select-placeholder'
  span.textContent = placeholder
  container.append(span)
}

function tagValueOf(element: Element): string {
  const htmlEl = element as HTMLElement
  if (htmlEl.dataset?.kxedSelectTag !== undefined) return htmlEl.dataset.kxedSelectTag
  if (htmlEl.dataset?.kxedSelectRemoveTag !== undefined) return htmlEl.dataset.kxedSelectRemoveTag
  const btn = element.querySelector<HTMLElement>(REMOVE_TAG_SELECTOR)
  if (btn?.dataset?.kxedSelectRemoveTag !== undefined) return btn.dataset.kxedSelectRemoveTag
  return htmlEl.dataset?.kxedValue ?? ''
}

function createTagCapsule(value: string, label: string): HTMLElement {
  const tag = document.createElement('span')
  tag.className = 'kxed-tag'
  tag.dataset.kxedSelectTag = value
  const text = document.createElement('span')
  text.textContent = label
  // 与服务端渲染的移除键一致：照 Mantine Pill 不进 Tab 序，触发器上的 Backspace 移除末项。
  const button = closeButton({ label: `Remove ${label}`, transparent: true, className: 'kxed-tag-close' })
  button.dataset.kxedSelectRemoveTag = value
  button.setAttribute('aria-hidden', 'true')
  button.tabIndex = -1
  tag.append(text, button)
  return tag
}

function syncTagCapsules(root: Element, selectedValues: string[], labelByValue: Map<string, string>, placeholder: string): boolean {
  const container = root.querySelector<HTMLElement>('.kxed-select-tags')
  const existingRemoveButtons = Array.from(root.querySelectorAll<HTMLElement>(REMOVE_TAG_SELECTOR)).filter((btn) => btn.closest('.kxed-select-panel') === root)
  if (!container && existingRemoveButtons.length === 0) return false
  const host = container ?? existingRemoveButtons[0]?.closest<HTMLElement>('.kxed-select-trigger-text, .kxed-select-trigger')
  if (!host) return false

  const existingTags = new Map<string, HTMLElement>()
  for (const tag of Array.from(host.querySelectorAll<HTMLElement>('[data-kxed-select-tag]'))) {
    const val = tagValueOf(tag)
    if (!selectedValues.includes(val)) tag.remove()
    else existingTags.set(val, tag)
  }
  for (const btn of existingRemoveButtons) {
    if (!btn.isConnected) continue
    const wrapper = btn.closest<HTMLElement>('[data-kxed-select-tag], .kxed-tag') ?? btn
    const val = tagValueOf(wrapper)
    if (!selectedValues.includes(val)) wrapper.remove()
    else existingTags.set(val, wrapper)
  }

  for (const ph of Array.from(host.querySelectorAll('.kxed-tree-select-placeholder'))) ph.remove()

  if (selectedValues.length === 0) {
    setPlaceholderContent(host, placeholder)
    return true
  }

  for (const val of selectedValues) {
    if (existingTags.has(val)) continue
    if (typeof document !== 'undefined' && typeof document.createElement === 'function') {
      host.append(createTagCapsule(val, labelByValue.get(val) ?? val))
    }
  }
  return true
}

export function syncSelectPanelUi(root: Element, rawValue: unknown, explicitPlaceholder?: string) {
  const input = selectHiddenInput(root)
  const multiple = isMultipleSelect(root, input)
  const separator = input?.dataset?.livecellSeparator || ','
  const selectedValues = normalizeSelectedValues(rawValue, multiple, separator)
  const placeholder = explicitPlaceholder ?? readSelectPlaceholder(root)

  const labelByValue = new Map<string, string>()
  const matchedLabels: string[] = []
  let matchedNonEmpty = false
  let matchedLead: Element | null = null
  const emptyOptions: HTMLElement[] = []

  const options = Array.from(root.querySelectorAll<HTMLElement>('[role="option"]')).filter((item) => item.closest('.kxed-select-panel') === root)
  for (const option of options) {
    const val = optionValue(option)
    if (val === null) continue
    if (val === '') {
      emptyOptions.push(option)
      continue
    }
    const label = optionLabel(option)
    labelByValue.set(val, label)
    const matched = selectedValues.includes(val)
    option.setAttribute('aria-selected', String(matched))
    if (option.hasAttribute('data-livecell-selected')) option.setAttribute('data-livecell-selected', String(matched))
    if (matched) {
      matchedNonEmpty = true
      matchedLabels.push(label)
      matchedLead ??= option.querySelector('[data-kxed-select-lead]')
    }
  }
  for (const empty of emptyOptions) {
    const isSelected = !matchedNonEmpty && selectedValues.length === 0
    empty.setAttribute('aria-selected', String(isSelected))
    if (empty.hasAttribute('data-livecell-selected')) empty.setAttribute('data-livecell-selected', String(isSelected))
  }

  if (multiple && syncTagCapsules(root, selectedValues, labelByValue, placeholder)) return

  const labelEl = Array.from(root.querySelectorAll<HTMLElement>('[data-livecell-selected-label], [data-kxed-select-label]')).find((el) => el.closest('.kxed-select-panel') === root) ?? Array.from(root.querySelectorAll<HTMLElement>('.kxed-select-trigger-text')).find((el) => el.closest('.kxed-select-panel') === root)
  if (!labelEl) return

  // 可搜索单选的触发器是输入框：已选项标签写在 placeholder 上，输入框的值留给搜索词。
  if (labelEl instanceof HTMLInputElement) {
    const chosen = matchedLabels[0] ?? selectedValues[0]
    labelEl.placeholder = chosen ?? placeholder
    if (chosen === undefined) labelEl.removeAttribute('data-kxed-has-value')
    else labelEl.setAttribute('data-kxed-has-value', '')
    return
  }

  if (multiple) {
    if (matchedLabels.length > 0) labelEl.textContent = matchedLabels.join(', ')
    else if (selectedValues.length > 0) labelEl.textContent = selectedValues.join(', ')
    else setPlaceholderContent(labelEl, placeholder)
    return
  }

  if (matchedLabels.length > 0) {
    labelEl.textContent = matchedLabels[0]
    if (matchedLead) labelEl.prepend(matchedLead.cloneNode(true))
  } else if (selectedValues.length > 0) labelEl.textContent = selectedValues[0]
  else setPlaceholderContent(labelEl, placeholder)
}

export function removeSelectTagValue(panel: Element, removeVal: string, triggerButton?: HTMLElement | null): boolean {
  const input = selectHiddenInput(panel)
  if (!input || input.disabled || input.readOnly) return false
  const separator = input.dataset?.livecellSeparator || ','
  const current = normalizeSelectedValues(input.value, true, separator)
  const next = current.filter((val) => val !== removeVal)
  if (next.length === current.length) return false

  const placeholder = readSelectPlaceholder(panel)
  const wasFocused = triggerButton && typeof document !== 'undefined' && document.activeElement === triggerButton
  input.value = next.join(separator)
  syncSelectPanelUi(panel, next, placeholder)
  if (typeof Event === 'function' && typeof input.dispatchEvent === 'function') {
    input.dispatchEvent(new Event('input', { bubbles: true }))
    input.dispatchEvent(new Event('change', { bubbles: true }))
  }
  if (wasFocused) {
    const remaining = Array.from(panel.querySelectorAll<HTMLElement>(REMOVE_TAG_SELECTOR)).filter((btn) => btn.closest('.kxed-select-panel') === panel && !btn.hasAttribute('disabled'))
    const focusBack = remaining[remaining.length - 1] ?? panel.querySelector<HTMLElement>('.kxed-select-trigger, [role="combobox"]')
    focusBack?.focus({ preventScroll: true })
  }
  return true
}
