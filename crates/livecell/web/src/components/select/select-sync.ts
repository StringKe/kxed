import { closeButton } from '#runtime/ui/close-button'
import { FIELD_PREFIX } from '#runtime/dom/field-path'
import { dispatchFieldEvents } from '#runtime/dom/field-write'

const HIDDEN_SELECT_INPUT = 'input[type="hidden"][data-livecell-model], input[type="hidden"][data-livecell-bind], input[type="hidden"][data-kxed-select-input]'
const REMOVE_TAG_SELECTOR = '[data-kxed-select-remove-tag]'

export function selectHiddenInput(root: Element) {
  if (typeof root.querySelectorAll !== 'function') return null
  for (const input of Array.from(root.querySelectorAll<HTMLInputElement>(HIDDEN_SELECT_INPUT))) {
    if (input.closest('.kxed-select-panel') === root) return input
  }
  return null
}

export function selectFieldPath(input: HTMLInputElement | null) {
  if (!input) return null
  const marker = (input.dataset?.livecellModel || input.dataset?.livecellBind) ?? ''
  return marker.startsWith(FIELD_PREFIX) ? marker.slice(FIELD_PREFIX.length) : null
}

export function readSelectPlaceholder(root: Element) {
  const fromAttr = (root as HTMLElement).dataset?.kxedPlaceholder
  if (fromAttr) return fromAttr
  const placeholderEl = root.querySelector<HTMLElement>('.kxed-tree-select-placeholder')
  if (placeholderEl?.textContent?.trim()) return placeholderEl.textContent.trim()
  const emptyOption = root.querySelector<HTMLElement>('.kxed-select-option-empty')
  const fromEmpty = emptyOption?.dataset?.livecellLabel || emptyOption?.textContent?.trim()
  return fromEmpty ?? ''
}

function isMultipleSelect(root: Element, input: HTMLInputElement | null) {
  return input?.dataset?.livecellValue === 'array' || root.hasAttribute('data-kxed-select-multiple') || root.querySelector(REMOVE_TAG_SELECTOR) !== null
}

function normalizeSelectedValues(rawValue: unknown, multiple: boolean, separator: string) {
  if (multiple) {
    if (Array.isArray(rawValue)) return rawValue.map((item) => (item == null ? '' : String(item))).filter((item) => item !== '')
    if (typeof rawValue === 'string') return rawValue ? rawValue.split(separator).filter(Boolean) : []
    if (rawValue == null) return []
    const text = String(rawValue as number | boolean)
    return text ? [text] : []
  }
  const single = rawValue == null ? '' : Array.isArray(rawValue) ? String(rawValue[0] ?? '') : String(rawValue as string | number | boolean)
  return single ? [single] : []
}

function optionValue(option: HTMLElement) {
  if (option.dataset?.kxedValue !== undefined) return option.dataset.kxedValue
  const attr = option.getAttribute('data-value')
  if (attr !== null) return attr
  return null
}

function optionLabel(option: HTMLElement) {
  return option.dataset?.kxedLabel || option.dataset?.livecellLabel || (option.textContent ?? '').trim()
}

function setPlaceholderContent(container: HTMLElement, placeholder: string) {
  container.textContent = ''
  if (!placeholder || typeof document === 'undefined' || typeof document.createElement !== 'function') return
  const span = document.createElement('span')
  span.className = 'kxed-tree-select-placeholder'
  span.textContent = placeholder
  container.append(span)
}

function tagValueOf(element: Element) {
  const htmlEl = element as HTMLElement
  if (htmlEl.dataset?.kxedSelectTag !== undefined) return htmlEl.dataset.kxedSelectTag
  if (htmlEl.dataset?.kxedSelectRemoveTag !== undefined) return htmlEl.dataset.kxedSelectRemoveTag
  const btn = element.querySelector<HTMLElement>(REMOVE_TAG_SELECTOR)
  if (btn?.dataset?.kxedSelectRemoveTag !== undefined) return btn.dataset.kxedSelectRemoveTag
  return htmlEl.dataset?.kxedValue ?? ''
}

function createTagCapsule(value: string, label: string, fieldPath: string | null, liveClick: boolean): HTMLElement {
  const tag = document.createElement('span')
  tag.className = 'kxed-tag kxed-select-tag'
  tag.dataset.kxedSelectTag = value
  tag.dataset.kxedSelectTagValue = value
  const text = document.createElement('span')
  text.textContent = label
  // 与服务端渲染的移除键一致：照 Mantine Pill 不进 Tab 序，触发器上的 Backspace 移除末项。
  const button = closeButton({ label: `Remove ${label}`, transparent: true, className: 'kxed-tag-close' })
  button.dataset.kxedSelectRemoveTag = value
  if (liveClick && fieldPath) {
    button.dataset.livecellClick = '$field.toggle'
    button.dataset.livecellParams = JSON.stringify([fieldPath, value])
  }
  button.setAttribute('aria-hidden', 'true')
  button.tabIndex = -1
  tag.append(text, button)
  return tag
}

function syncTagCapsules(root: Element, selectedValues: string[], labelByValue: Map<string, string>, placeholder: string, fieldPath: string | null) {
  const container = root.querySelector<HTMLElement>('.kxed-select-tags, [data-kxed-tag-host]')
  const existingRemoveButtons = Array.from(root.querySelectorAll<HTMLElement>(REMOVE_TAG_SELECTOR)).filter((btn) => btn.closest('.kxed-select-panel') === root)
  const triggerText = root.hasAttribute('data-kxed-select-multiple') ? (Array.from(root.querySelectorAll<HTMLElement>('.kxed-select-trigger-text')).find((el) => el.closest('.kxed-select-panel') === root && !el.hasAttribute('data-livecell-selected-label')) ?? null) : null
  if (!container && existingRemoveButtons.length === 0 && !triggerText) return false
  const host = container ?? existingRemoveButtons[0]?.closest<HTMLElement>('.kxed-select-trigger-text, .kxed-select-trigger') ?? triggerText
  if (!host) return false
  host.dataset.kxedTagHost = 'true'
  // 远程搜索可能一项也没搜到，列表里没有选项时看已有标签与提交方式。
  const liveClick = root.querySelector('[data-livecell-click="$field.toggle"], [data-kxed-commit-on-close]') !== null

  const existingTags = new Map<string, HTMLElement>()
  for (const tag of Array.from(host.querySelectorAll<HTMLElement>('[data-kxed-select-tag], [data-kxed-select-tag-value]'))) {
    const val = tag.dataset.kxedSelectTagValue ?? tagValueOf(tag)
    if (!selectedValues.includes(val)) tag.remove()
    else existingTags.set(val, tag)
  }
  for (const btn of existingRemoveButtons) {
    if (!btn.isConnected) continue
    const wrapper = btn.closest<HTMLElement>('[data-kxed-select-tag], [data-kxed-select-tag-value], .kxed-tag') ?? btn
    const val = wrapper.dataset.kxedSelectTagValue ?? tagValueOf(wrapper)
    if (!selectedValues.includes(val)) wrapper.remove()
    else existingTags.set(val, wrapper)
  }

  for (const ph of Array.from(host.querySelectorAll('.kxed-tree-select-placeholder'))) ph.remove()

  if (selectedValues.length === 0) {
    host.classList.remove('kxed-select-tags')
    setPlaceholderContent(host, placeholder)
    return true
  }

  host.classList.add('kxed-select-tags')
  for (const val of selectedValues) {
    if (existingTags.has(val)) continue
    if (typeof document !== 'undefined' && typeof document.createElement === 'function') {
      host.append(createTagCapsule(val, labelByValue.get(val) ?? val, fieldPath, liveClick))
    }
  }
  return true
}

function syncClear(root: Element, hasSelection: boolean) {
  const clearBtn = Array.from(root.querySelectorAll<HTMLElement>('.kxed-select-clear')).find((el) => el.closest('.kxed-select-panel') === root)
  if (clearBtn) clearBtn.hidden = !hasSelection
}

// `knownLabels` 给出已选但不在当前列表里的选项名称。
export function syncSelectPanelUi(root: Element, rawValue: unknown, explicitPlaceholder?: string, knownLabels?: ReadonlyMap<string, string>) {
  const input = selectHiddenInput(root)
  const fieldPath = selectFieldPath(input)
  const multiple = isMultipleSelect(root, input)
  const separator = input?.dataset?.livecellSeparator || ','
  const selectedValues = normalizeSelectedValues(rawValue, multiple, separator)
  const placeholder = explicitPlaceholder ?? readSelectPlaceholder(root)

  const labelByValue = new Map<string, string>(knownLabels)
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
    const check = option.querySelector<HTMLElement>(':scope > .kxed-select-option-check')
    if (check) check.setAttribute('data-checked', String(matched))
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

  syncClear(root, selectedValues.length > 0)

  if (multiple && syncTagCapsules(root, selectedValues, labelByValue, placeholder, fieldPath)) return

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
  else if (labelEl.hasAttribute('data-kxed-select-label')) {
    // 轻量下拉没有单独的占位：与服务端一样写空值选项的标签，没有空值选项时写第一项。
    const idle = emptyOptions.at(0) ?? options.at(0)
    labelEl.textContent = idle ? optionLabel(idle) : ''
  } else setPlaceholderContent(labelEl, placeholder)
}

export function removeSelectTagValue(panel: Element, removeVal: string, triggerButton?: HTMLElement | null) {
  const input = selectHiddenInput(panel)
  if (!input || input.disabled || input.readOnly) return false
  const separator = input.dataset?.livecellSeparator || ','
  const current = normalizeSelectedValues(input.value, true, separator)
  const next = current.filter((val) => val !== removeVal)
  if (next.length === current.length) return false

  const placeholder = readSelectPlaceholder(panel)
  const wasFocused = typeof document !== 'undefined' && !!triggerButton && document.activeElement === triggerButton
  input.value = next.join(separator)
  syncSelectPanelUi(panel, next, placeholder)
  dispatchFieldEvents(input)
  if (wasFocused) {
    const remaining = Array.from(panel.querySelectorAll<HTMLElement>(REMOVE_TAG_SELECTOR)).filter((btn) => btn.closest('.kxed-select-panel') === panel && !btn.hasAttribute('disabled'))
    const focusBack = remaining[remaining.length - 1] ?? panel.querySelector<HTMLElement>('.kxed-select-trigger, [role="combobox"]')
    focusBack?.focus({ preventScroll: true })
  }
  return true
}
