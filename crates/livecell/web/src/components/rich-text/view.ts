import { fill, type Text } from './config'
import type { ImageRow } from './images'
import type { Mode } from './surface'

export type Width = 'phone' | 'desktop'

export interface ViewActions {
  mode(mode: Mode): void
  tidy(): void
  width(width: Width): void
  retry(key: string): void
  replace(key: string): void
  remove(key: string): void
  describe(key: string, alt: string): void
}

interface Item {
  element: HTMLLIElement
  name: HTMLSpanElement
  state: HTMLSpanElement
  alt: HTMLInputElement
  actions: HTMLSpanElement
  retry: HTMLButtonElement
}

function node<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, content = '') {
  const element = document.createElement(tag)
  element.className = className
  element.textContent = content
  return element
}

function button(label: string, run: () => void, className = 'kxed-richtext-button') {
  const element = node('button', className, label)
  element.type = 'button'
  element.addEventListener('click', run)
  return element
}

const STATE_TEXT = { ready: 'imageReady', pending: 'imagePending', uploading: 'imageUploading', importing: 'imageImporting', failed: 'imageFailed' } as const

let hints = 0

// 整块界面由组件建在服务端给的挂载元素里：上面一行切换，下面编辑区或代码框，再下面状态、图片清单与字数。
export class View {
  readonly #busy = node('span', '')
  readonly #alert = node('span', 'kxed-richtext-alert')
  readonly #notice = node('div', 'kxed-richtext-notice')
  readonly #list = node('ul', 'kxed-richtext-images')
  readonly #count = node('div', 'kxed-richtext-count')
  readonly #tabs: Record<Mode, HTMLButtonElement>
  readonly #tidy: HTMLButtonElement
  readonly #widths: Record<Width, HTMLButtonElement>
  readonly #text: Text
  readonly #actions: ViewActions
  #listed = ''
  #picking = ''
  readonly #items = new Map<string, Item>()
  readonly root = node('div', 'kxed-richtext')
  readonly body = node('div', 'kxed-richtext-body')
  readonly status = node('div', 'kxed-richtext-status')
  readonly picker = node('input', '')
  // HTML 代码框的按键提示，代码框用 aria-describedby 指向它。
  readonly keys = node('div', 'kxed-richtext-keys')

  constructor(mount: HTMLElement, text: Text, actions: ViewActions) {
    this.#text = text
    this.#actions = actions
    const tab = (mode: Mode, label: string) => {
      const element = button(label, () => actions.mode(mode), 'kxed-richtext-tab')
      element.setAttribute('role', 'tab')
      element.dataset.mode = mode
      return element
    }
    this.#tabs = { rich: tab('rich', text.richMode), html: tab('html', text.htmlMode) }
    const tablist = node('div', 'kxed-richtext-tabs')
    tablist.setAttribute('role', 'tablist')
    tablist.append(this.#tabs.rich, this.#tabs.html)
    tablist.addEventListener('keydown', (event) => {
      if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
      const next = this.root.dataset.mode === 'rich' ? this.#tabs.html : this.#tabs.rich
      next.click()
      next.focus()
    })
    this.#tidy = button(text.tidy, () => actions.tidy())
    this.#tidy.dataset.action = 'tidy'
    const width = (value: Width, label: string) => {
      const element = button(label, () => actions.width(value))
      element.dataset.width = value
      return element
    }
    this.#widths = { phone: width('phone', text.phoneWidth), desktop: width('desktop', text.desktopWidth) }
    const tools = node('div', 'kxed-richtext-tools')
    tools.append(this.#tidy, this.#widths.phone, this.#widths.desktop)
    const bar = node('div', 'kxed-richtext-bar')
    bar.append(tablist, tools)

    this.status.tabIndex = -1
    this.#busy.setAttribute('role', 'status')
    this.#alert.setAttribute('role', 'alert')
    this.#notice.setAttribute('role', 'status')
    this.status.append(this.#busy, this.#alert)
    this.keys.id = `kxed-richtext-keys-${(hints += 1)}`
    this.picker.type = 'file'
    this.picker.hidden = true
    this.picker.addEventListener('input', (event) => event.stopPropagation())
    this.picker.addEventListener('change', (event) => event.stopPropagation())
    this.root.append(bar, this.#notice, this.keys, this.body, this.status, this.#list, this.#count, this.picker)
    mount.replaceChildren(this.root)
    this.setMode('rich')
    this.setWidth('phone')
  }

  #item({ key, thumbnail }: ImageRow): Item {
    const element = node('li', 'kxed-richtext-image')
    const picture = node(thumbnail ? 'img' : 'span', 'kxed-richtext-thumbnail')
    if (thumbnail) picture.setAttribute('src', thumbnail)
    picture.setAttribute('alt', '')
    const name = node('span', 'kxed-richtext-image-name')
    const state = node('span', 'kxed-richtext-image-state')
    const alt = node('input', 'kxed-richtext-image-alt')
    alt.type = 'text'
    alt.placeholder = this.#text.imageAlt
    const describe = (event: Event) => {
      event.stopPropagation()
      if (!(event instanceof InputEvent && event.isComposing)) this.#actions.describe(key, alt.value)
    }
    for (const type of ['input', 'change', 'compositionend']) alt.addEventListener(type, describe)
    // 回车不提交外层表单。
    alt.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') event.preventDefault()
    })
    const actions = node('span', 'kxed-richtext-image-actions')
    actions.append(
      button(this.#text.replace, () => this.#actions.replace(key)),
      button(this.#text.remove, () => this.#actions.remove(key)),
    )
    element.append(picture, name, alt, state, actions)
    return { element, name, state, alt, actions, retry: button(this.#text.retry, () => this.#actions.retry(key)) }
  }

  setMode(mode: Mode) {
    this.root.dataset.mode = mode
    this.#tidy.hidden = mode !== 'html'
    this.keys.hidden = mode !== 'html'
    for (const [name, element] of Object.entries(this.#tabs)) {
      element.setAttribute('aria-selected', String(name === mode))
      element.tabIndex = name === mode ? 0 : -1
    }
  }

  setWidth(width: Width) {
    this.root.dataset.width = width
    for (const [name, element] of Object.entries(this.#widths)) element.setAttribute('aria-pressed', String(name === width))
  }

  setLocked(locked: string) {
    this.#tidy.disabled = locked !== ''
    for (const element of Object.values(this.#tabs)) element.disabled = locked === 'disabled'
    this.#list.inert = locked !== ''
  }

  setStatus(busy: string, alert: string, pending: boolean) {
    if (this.#busy.textContent !== busy) this.#busy.textContent = busy
    if (this.#alert.textContent !== alert) this.#alert.textContent = alert
    this.status.toggleAttribute('data-kxed-pending', pending)
  }

  say(message: string) {
    this.#notice.textContent = message
  }

  setCount(characters: number) {
    this.#count.textContent = fill(this.#text.characters, { count: characters })
  }

  pick(accept: string, chosen: (key: string, file: File) => void, key: string) {
    this.#picking = key
    this.picker.accept = accept
    this.picker.onchange = () => {
      const file = this.picker.files?.[0]
      this.picker.value = ''
      if (file) chosen(this.#picking, file)
    }
    this.picker.click()
  }

  // 按键复用条目：整表重建会让正在填替代文字的输入框丢焦点。
  setImages(rows: ImageRow[]) {
    const signature = JSON.stringify(rows)
    if (signature === this.#listed) return
    this.#listed = signature
    this.#list.setAttribute('aria-label', this.#text.images)
    const elements = rows.map((row, index) => {
      const item = this.#items.get(row.key) ?? this.#item(row)
      this.#items.set(row.key, item)
      item.element.dataset.state = row.state
      // 已有图片的 name 是整条地址，列里只放末段，全称留在悬停提示。
      item.name.textContent = `${index + 1}. ${row.name.split(/[?#]/)[0]?.split('/').filter(Boolean).pop() ?? row.name}`
      item.name.title = row.name
      item.state.textContent = [this.#text[STATE_TEXT[row.state]], row.line ? fill(this.#text.line, { line: row.line }) : '', row.error].filter(Boolean).join(' · ')
      item.alt.hidden = row.alt === null
      item.alt.setAttribute('aria-label', `${this.#text.imageAlt} ${index + 1}`)
      if (document.activeElement !== item.alt) item.alt.value = row.alt ?? ''
      if (row.state !== 'failed') item.retry.remove()
      else if (!item.retry.isConnected) item.actions.prepend(item.retry)
      return item.element
    })
    for (const [key, item] of this.#items) {
      if (elements.includes(item.element)) continue
      item.element.remove()
      this.#items.delete(key)
    }
    elements.forEach((element, index) => {
      if (this.#list.children[index] !== element) this.#list.insertBefore(element, this.#list.children[index] ?? null)
    })
  }
}
