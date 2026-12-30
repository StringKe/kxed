import { isFormControl } from './patch-guards'

const STATE_ATTRIBUTES = ['aria-selected', 'aria-checked', 'aria-pressed']

type FormControl = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement

interface Entry {
  attributes: Map<string, string | null>
  control?: { value: string; checked: boolean; selected: boolean[] }
  text?: string
}

const isControl = (element: Element): element is FormControl => isFormControl(element)

// 乐观写入之前的现场：每个元素的每个字段只记第一次见到的值，回滚时按它还原。
export class Snapshot {
  readonly #entries = new Map<Element, Entry>()

  #entry(element: Element) {
    let entry = this.#entries.get(element)
    if (!entry) this.#entries.set(element, (entry = { attributes: new Map() }))
    return entry
  }

  attribute(element: Element, name: string) {
    const entry = this.#entry(element)
    if (!entry.attributes.has(name)) entry.attributes.set(name, element.getAttribute(name))
  }

  content(element: Element) {
    const entry = this.#entry(element)
    if (entry.control || entry.text !== undefined) return
    if (isControl(element)) {
      entry.control = {
        value: element.value,
        checked: element instanceof HTMLInputElement && element.checked,
        selected: element instanceof HTMLSelectElement ? Array.from(element.options, (option) => option.selected) : [],
      }
    } else entry.text = element.textContent ?? ''
  }

  checkbox(element: HTMLInputElement, checked: boolean) {
    const entry = this.#entry(element)
    entry.control ??= { value: element.value, checked, selected: [] }
  }

  // 前一条操作失败而后一条还在途时，后一条的回滚点退回前一条之前的状态。
  inherit(older: Snapshot) {
    for (const [element, old] of older.#entries) {
      const entry = this.#entry(element)
      for (const [name, value] of old.attributes) entry.attributes.set(name, value)
      if (old.control) entry.control = old.control
      if (old.text !== undefined) entry.text = old.text
    }
  }

  restore() {
    for (const [element, entry] of this.#entries) {
      if (!element.isConnected) continue
      for (const [name, value] of entry.attributes) {
        if (value === null) element.removeAttribute(name)
        else element.setAttribute(name, value)
      }
      if (entry.text !== undefined) element.textContent = entry.text
      if (entry.control && isControl(element)) restoreControl(element, entry.control)
    }
  }
}

function restoreControl(element: FormControl, state: NonNullable<Entry['control']>) {
  if (element instanceof HTMLSelectElement) {
    for (let index = 0; index < element.options.length; index += 1) element.options[index].selected = state.selected[index] ?? false
  } else if (element instanceof HTMLInputElement && (element.type === 'checkbox' || element.type === 'radio')) element.checked = state.checked
  else element.value = state.value
}

export function setSelected(peer: HTMLElement, selected: boolean, snapshot: Snapshot | null) {
  const text = String(selected)
  // 日历的选中态在按钮外层的网格单元上。
  const cell = peer.parentElement?.matches('td[aria-selected]') ? peer.parentElement : null
  for (const holder of cell ? [peer, cell] : [peer]) {
    for (const name of STATE_ATTRIBUTES) {
      if (!holder.hasAttribute(name)) continue
      snapshot?.attribute(holder, name)
      holder.setAttribute(name, text)
    }
  }
  snapshot?.attribute(peer, 'data-livecell-selected')
  peer.setAttribute('data-livecell-selected', text)
  const check = peer.querySelector<HTMLElement>(':scope > .kxed-select-option-check')
  if (check) {
    snapshot?.attribute(check, 'data-checked')
    check.setAttribute('data-checked', text)
  }
}

export function writeLabel(element: HTMLElement, label: string, snapshot: Snapshot | null) {
  snapshot?.content(element)
  if (isControl(element)) element.value = label
  else element.textContent = label
}

export function labelOf(element: HTMLElement) {
  return element.dataset.livecellLabel ?? (element.textContent || '').trim()
}

export function labelElements(path: string) {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-livecell-selected-label]')).filter((element) => element.getAttribute('data-livecell-selected-label') === path)
}

// 日期时间按钮里的文字：要带当前时刻，服务端不标 selected-label，由载体所在的选择器找到。
export function dateTimeTexts(carriers: readonly Element[]) {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-livecell-time-picker] [data-kxed-date-text]')).filter((element) => {
    const picker = element.closest('[data-livecell-time-picker]')
    return carriers.some((carrier) => picker?.contains(carrier))
  })
}

// 日期区间清空后两端各自显示占位；选中区间时由 date-range 指令重画。
export function clearRangeTexts(carriers: readonly Element[], snapshot: Snapshot | null) {
  for (const text of carriers.flatMap((carrier) => Array.from(carrier.closest('[data-livecell-date-range]')?.querySelectorAll<HTMLElement>('[data-kxed-range-text]') ?? []))) {
    snapshot?.attribute(text, 'class')
    writeLabel(text, text.dataset.kxedPlaceholder ?? '', snapshot)
    text.classList.add('kxed-date-input-placeholder')
  }
}

// 单值日期选择器清空后的文字是占位，外观跟着值切换。
export function markDateTexts(carriers: readonly Element[], empty: boolean, snapshot: Snapshot | null) {
  for (const text of carriers.flatMap((carrier) => Array.from(carrier.closest('.kxed-date-picker')?.querySelectorAll<HTMLElement>('[data-kxed-date-text][data-kxed-placeholder]') ?? []))) {
    snapshot?.attribute(text, 'class')
    text.classList.toggle('kxed-date-input-placeholder', empty)
  }
}

// 下拉触发器上的文字、标签与清除键跟着载体的值重画。
export function syncSelectPanels(carriers: readonly Element[], value: unknown) {
  for (const carrier of carriers) {
    const panel = carrier.closest('.kxed-select-panel')
    if (panel) window.Kxed?.syncSelectPanelUi?.(panel, value)
  }
}

// 与被点元素触发同一动作、作用在同一字段上的全部选项，连同各自的 params[1]。
export function clickPeers(method: string, path: string) {
  const peers: Array<[HTMLElement, unknown]> = []
  for (const element of Array.from(document.querySelectorAll<HTMLElement>('[data-livecell-click]'))) {
    if (element.getAttribute('data-livecell-click') !== method) continue
    try {
      const params: unknown = JSON.parse(element.getAttribute('data-livecell-params') ?? '[]')
      if (Array.isArray(params) && params[0] === path) peers.push([element, params[1]])
    } catch {
      continue
    }
  }
  return peers
}

// 页面里同一 data-livecell-update 路径的元素，连同各自声明的值。
export function updatePeers(target: string) {
  const peers: Array<[HTMLElement, unknown]> = []
  for (const element of Array.from(document.querySelectorAll<HTMLElement>('[data-livecell-update]'))) {
    if (element.getAttribute('data-livecell-update') !== target) continue
    try {
      peers.push([element, JSON.parse(element.getAttribute('data-livecell-update-value') ?? 'null')])
    } catch {
      continue
    }
  }
  return peers
}
