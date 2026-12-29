import { expect, it, vi } from 'vite-plus/test'
import { announceExpired } from '../expired-notice'
import { TOAST_DURATION_MS } from '#runtime/ui/form-draft-toast'
import { restoreFormDraft, saveFormDraft } from '../form-draft'
import { defined } from '#tests/defined'
import { bootDocument, FakeElement, focusedElement } from './expired-harness'

const notices = (body: FakeElement) => body.children.filter((child) => child.getAttribute('role') === 'alertdialog')
const banners = (body: FakeElement) => body.children.filter((child) => child.className === 'kxed-expired-banner')
const find = (element: FakeElement, className: string) => defined(element.find(className), className)
const click = (element: FakeElement) => defined(element.listeners.get('click'), '点击监听')()

function memoryStorage() {
  const store = new Map<string, string>()
  const storage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => store.set(k, String(v)),
    removeItem: (k: string) => store.delete(k),
  }
  return { store, storage }
}

class FakeEvent {
  type: string

  constructor(type: string) {
    this.type = type
  }
}

it('过期页面没有改动时静默自动重载，不弹阻塞对话框', () => {
  const { events, reloads, root, body } = bootDocument()
  announceExpired('gone')

  expect(events.map((event) => [event.type, event.detail, event.cancelable])).toStrictEqual([['livecell:expired', { reason: 'gone' }, true]])
  expect(reloads.length, '服务端重启后干净页面静默重载').toBe(1)
  expect(notices(body).length, '从不渲染阻塞的 alertdialog 遮罩').toBe(0)
  expect(banners(body).length, '静默重载时不需要横幅').toBe(0)
  expect(root.getAttribute('inert'), '页面从不锁成 inert').toBe(null)
})

it('冷却期内再次过期时改用非阻塞横幅，不循环重载', () => {
  const { reloads, root, body } = bootDocument()
  const store = new Map([['kxed:livecell:auto-reload', String(Date.now())]])
  Object.assign(window, {
    sessionStorage: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, String(value)),
    },
  })

  announceExpired('remount')

  expect(reloads.length, '冷却期阻止循环重载').toBe(0)
  expect(notices(body).length, '从不用阻塞弹窗锁住屏幕').toBe(0)
  expect(root.getAttribute('inert')).toBe(null)
  const [shown] = banners(body)
  expect(shown, '退回到非阻塞横幅').toBeTruthy()
  const banner = defined(shown, '横幅')
  expect(banner.getAttribute('role')).toBe('status')
  const title = find(banner, 'kxed-expired-title')
  const message = find(banner, 'kxed-expired-message')
  expect(banner.getAttribute('aria-labelledby')).toBe(title.id)
  expect(banner.getAttribute('aria-describedby')).toBe(message.id)
  expect(title.textContent).toBe('This page has expired')
  const reload = find(banner, 'kxed-expired-reload')
  expect(reload.textContent).toBe('Reload')
  expect(reload.className).toBe('kxed-button kxed-color-primary kxed-expired-reload')
  click(reload)
  expect(reloads.length).toBe(1)
})

it('页面根节点上的文案覆盖兜底横幅的内置文案', () => {
  const { body } = bootDocument({ livecellExpiredTitle: '页面已失效', livecellExpiredMessage: '请重新加载页面。', livecellExpiredAction: '重新加载' })
  announceExpired('unauthorized')
  const [shown] = banners(body)

  expect(shown).toBeTruthy()
  const banner = defined(shown, '横幅')
  expect(find(banner, 'kxed-expired-title').textContent).toBe('页面已失效')
  expect(find(banner, 'kxed-expired-message').textContent).toBe('请重新加载页面。')
  expect(find(banner, 'kxed-expired-reload').textContent).toBe('重新加载')
})

it('应用阻止默认行为时保留自己的界面，不自动重载', () => {
  const { events, reloads, root, body } = bootDocument()
  window.addEventListener('livecell:expired', (event) => event.preventDefault())
  announceExpired('gone')

  expect(events.length).toBe(1)
  expect(reloads.length).toBe(0)
  expect(notices(body).length).toBe(0)
  expect(banners(body).length).toBe(0)
  expect(root.getAttribute('inert')).toBe(null)
})

it('重复过期时每次都派发事件，但最多显示一条横幅', () => {
  const { events, body } = bootDocument()
  announceExpired('unauthorized')
  announceExpired('gone')

  expect(events.map((event) => event.detail)).toStrictEqual([{ reason: 'unauthorized' }, { reason: 'gone' }])
  expect(banners(body).length).toBe(1)
})

it('表单有未保存改动时显示非阻塞横幅，不锁页面', () => {
  const { reloads, root, body } = bootDocument()
  const dirtyFlag = new FakeElement('div')
  Object.assign(document, {
    querySelector: (selector: string) => {
      if (selector === '[data-livecell-page]') return root
      if (selector.includes('data-livecell-dirty="true"')) return dirtyFlag
      return null
    },
  })

  announceExpired('gone')

  expect(notices(body).length, '不能渲染阻塞的 alertdialog 遮罩').toBe(0)
  expect(root.getAttribute('inert'), '有改动的页面必须保持可操作，方便复制草稿').toBe(null)
  expect(focusedElement(), '不能从用户输入处抢走焦点').toBe(null)

  const shown = body.children.find((child) => child.className === 'kxed-expired-banner')
  expect(shown, '挂上非阻塞横幅').toBeTruthy()
  const banner = defined(shown, '横幅')
  expect(banner.getAttribute('role')).toBe('status')
  expect(banner.getAttribute('aria-modal')).toBe(null)
  expect(banner.style.position, '横幅定位由 CSS 控制').toBe(undefined)
  expect(banner.style.right, '横幅水平对齐由 CSS 控制').toBe(undefined)
  expect(banner.style.bottom, '横幅垂直偏移由 CSS 控制').toBe(undefined)
  expect(banner.style.zIndex, 'z-index 由 CSS token 控制').toBe(undefined)
  expect(banner.style.maxWidth, 'max-width 由 CSS 控制').toBe(undefined)

  const reload = find(banner, 'kxed-expired-reload')
  const dismiss = find(banner, 'kxed-expired-dismiss')
  expect(reload && dismiss, '横幅提供重新加载与关闭按钮').toBeTruthy()

  click(reload)
  expect(reloads.length).toBe(1)

  click(dismiss)
  expect(body.children.includes(banner), '关闭按钮移除横幅').toBe(false)
})

it('页面有编辑过的 textarea 或聚焦中的输入框时显示非阻塞横幅，不抢焦点', () => {
  const { root, body } = bootDocument()
  class FakeTextArea extends FakeElement {
    defaultValue = ''
    value = 'unsaved draft'
    disabled = false
    readOnly = false

    constructor() {
      super('textarea')
    }
  }
  const draft = new FakeTextArea()
  body.querySelector = () => null
  Object.assign(body, { querySelectorAll: (selector: string) => (selector.includes('textarea') ? [draft] : []) })
  const prevTextArea = globalThis.HTMLTextAreaElement
  vi.stubGlobal('HTMLTextAreaElement', FakeTextArea)
  Object.assign(document, { activeElement: draft })
  try {
    announceExpired('gone')
    expect(notices(body).length).toBe(0)
    expect(root.getAttribute('inert')).toBe(null)
    expect(focusedElement()).toBe(null)
    expect(body.children.some((child) => child.className === 'kxed-expired-banner')).toBeTruthy()
  } finally {
    vi.stubGlobal('HTMLTextAreaElement', prevTextArea)
  }
})

interface InputOptions {
  type?: string
  name?: string
  value?: string
  defaultValue?: string
  checked?: boolean
  defaultChecked?: boolean
  attrs?: Record<string, string>
  dataset?: Record<string, string>
}

it('自定义 Select 的隐藏载体有改动时显示非阻塞横幅，重载前存草稿，重载后恢复并弹通知', () => {
  const { store, storage } = memoryStorage()

  class FakeInput extends FakeElement {
    type: string
    name: string
    value: string
    defaultValue: string
    checked: boolean
    defaultChecked: boolean
    disabled = false
    readOnly = false
    dispatched: string[] = []

    constructor({ type = 'text', name = '', value = '', defaultValue = '', checked = false, defaultChecked = false, attrs = {}, dataset = {} }: InputOptions = {}) {
      super('input')
      this.type = type
      this.name = name
      this.value = value
      this.defaultValue = defaultValue
      this.checked = checked
      this.defaultChecked = defaultChecked
      this.dataset = dataset
      for (const [k, v] of Object.entries(attrs)) this.setAttribute(k, v)
    }

    hasAttribute(name: string) {
      return this.attributes.has(name)
    }

    matches() {
      return false
    }

    override closest() {
      return null
    }

    dispatchEvent(ev: { type: string }) {
      this.dispatched.push(ev.type)
      return true
    }
  }

  const prevInput = globalThis.HTMLInputElement
  const prevEvent = globalThis.Event
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('Event', FakeEvent)

  try {
    const { reloads, body } = bootDocument()
    Object.assign(document, { documentElement: { lang: 'zh-CN' } })
    Object.assign(window, { location: { pathname: '/admin/targets/create', search: '', reload: () => reloads.push(true) }, sessionStorage: storage })

    const selectHidden = new FakeInput({
      type: 'hidden',
      name: 'kind',
      value: '9nice',
      defaultValue: '',
      attrs: { 'data-livecell-model': 'field:kind' },
      dataset: { livecellModel: 'field:kind' },
    })
    const codeInput = new FakeInput({ type: 'text', name: 'code', value: 'promo-01', defaultValue: '' })
    const toggle = new FakeInput({ type: 'checkbox', name: 'enabled', checked: true, defaultChecked: false })
    const ev1 = new FakeInput({ type: 'checkbox', name: 'events', value: 'visit', checked: true, defaultChecked: true, dataset: { livecellValue: 'array' } })
    const ev2 = new FakeInput({ type: 'checkbox', name: 'events', value: 'register', checked: false, defaultChecked: true, dataset: { livecellValue: 'array' } })

    const controls = [selectHidden, codeInput, toggle, ev1, ev2]
    Object.assign(body, { querySelectorAll: (selector: string) => (selector.includes('input') ? controls : []) })

    // 仅改了自定义 Select 的 hidden input 也能触发非阻塞横幅而不是全屏弹窗。
    codeInput.value = ''
    toggle.checked = false
    ev2.checked = true
    announceExpired('gone')
    expect(notices(body).length, '自定义隐藏载体的改动不能弹阻塞弹窗').toBe(0)
    const banner = body.children.find((child) => child.className === 'kxed-expired-banner')
    expect(banner, '改过的自定义 Select 显示非阻塞横幅').toBeTruthy()

    // 填入更多草稿并点击「重新加载」，草稿写入 sessionStorage。
    codeInput.value = 'promo-01'
    toggle.checked = true
    ev2.checked = false
    click(find(defined(banner, '横幅'), 'kxed-expired-reload'))
    expect(reloads.length).toBe(1)
    expect(store.has('kxed:form-draft:/admin/targets/create')).toBe(true)

    // 模拟刷新后全新表单 DOM，调用 restoreFormDraft 自动恢复并弹出提示条，且草稿一次性消费。
    const fresh = bootDocument()
    Object.assign(document, { documentElement: { lang: 'zh-CN' } })
    Object.assign(window, { location: { pathname: '/admin/targets/create', search: '', reload: () => {} }, sessionStorage: storage })

    const freshSelect = new FakeInput({
      type: 'hidden',
      name: 'kind',
      value: '',
      defaultValue: '',
      attrs: { 'data-livecell-model': 'field:kind' },
      dataset: { livecellModel: 'field:kind' },
    })
    const freshCode = new FakeInput({ type: 'text', name: 'code', value: '', defaultValue: '' })
    const freshToggle = new FakeInput({ type: 'checkbox', name: 'enabled', checked: false, defaultChecked: false })
    const freshEv1 = new FakeInput({ type: 'checkbox', name: 'events', value: 'visit', checked: true, defaultChecked: true, dataset: { livecellValue: 'array' } })
    const freshEv2 = new FakeInput({ type: 'checkbox', name: 'events', value: 'register', checked: true, defaultChecked: true, dataset: { livecellValue: 'array' } })
    Object.assign(fresh.body, { querySelectorAll: (selector: string) => (selector.includes('input') ? [freshSelect, freshCode, freshToggle, freshEv1, freshEv2] : []) })

    const restored = restoreFormDraft(globalThis.document)
    expect(restored).toBe(4)
    expect(freshSelect.value).toBe('9nice')
    expect(freshCode.value).toBe('promo-01')
    expect(freshToggle.checked).toBe(true)
    expect(freshEv1.checked).toBe(true)
    expect(freshEv2.checked).toBe(false)
    expect(fresh.root.getAttribute('data-kxed-form-dirty')).toBe('true')
    expect(store.has('kxed:form-draft:/admin/targets/create'), '草稿只能消费一次').toBe(false)
    const stack = find(fresh.body, 'kxed-notifications')
    expect(stack, '草稿恢复通知挂在 notificationStack').toBeTruthy()
    const toast = find(stack, 'kxed-draft-restored-toast')
    expect(toast, '显示草稿恢复通知').toBeTruthy()
    expect(toast.style.zIndex, '不能用内联样式覆盖 z-index').toBe(undefined)
    expect(find(toast, 'kxed-command-notice-title').textContent).toBe('已恢复刷新前填写的草稿')
    const closeBtn = find(toast, 'kxed-close-button')
    expect(closeBtn.getAttribute('aria-label')).toBe('关闭')
    expect(saveFormDraft(globalThis.document)).toBe(true)

    // Clicking the undo/discard draft button restores original pre-draft values and clears dirty marker
    const discardBtn = find(toast, 'kxed-button')
    expect(discardBtn.textContent).toBe('撤销草稿')
    Object.assign(fresh.root, { querySelectorAll: () => [] })
    Object.assign(document, { querySelectorAll: (sel: string) => (sel.includes('data-kxed-form-dirty') ? [fresh.root] : []) })
    click(discardBtn)
    expect(freshSelect.value).toBe('')
    expect(freshCode.value).toBe('')
    expect(freshToggle.checked).toBe(false)
    expect(freshEv2.checked).toBe(true)
    expect(fresh.root.getAttribute('data-kxed-form-dirty')).toBe(null)
    expect(stack.find('kxed-draft-restored-toast')).toBe(null)
  } finally {
    vi.stubGlobal('HTMLInputElement', prevInput)
    vi.stubGlobal('Event', prevEvent)
  }
})

it('草稿恢复通知停留 8000ms，悬停或聚焦时暂停倒计时', () => {
  vi.useFakeTimers()
  const { store, storage } = memoryStorage()
  class FakeInput extends FakeElement {
    type = 'text'
    name: string
    value: string
    defaultValue = ''
    disabled = false
    readOnly = false

    constructor(name: string, value: string) {
      super('input')
      this.name = name
      this.value = value
    }

    hasAttribute() {
      return false
    }

    matches() {
      return false
    }

    override closest() {
      return null
    }

    dispatchEvent() {
      return true
    }
  }
  const prevInput = globalThis.HTMLInputElement
  const prevEvent = globalThis.Event
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('Event', FakeEvent)

  try {
    const bootWithDraft = () => {
      store.set('kxed:form-draft:/form', JSON.stringify({ savedAt: Date.now(), viewer: '', entries: { 'name:title': { kind: 'value', value: 'Saved' } } }))
      const env = bootDocument()
      Object.assign(document, { documentElement: { lang: 'zh-CN' } })
      Object.assign(window, { location: { pathname: '/form', search: '', reload: () => {} }, sessionStorage: storage })
      const input = new FakeInput('title', '')
      Object.assign(env.body, { querySelectorAll: (sel: string) => (sel.includes('input') ? [input] : []) })
      expect(restoreFormDraft(globalThis.document)).toBe(1)
      const stack = find(env.body, 'kxed-notifications')
      const toast = find(stack, 'kxed-draft-restored-toast')
      expect(toast).toBeTruthy()
      return { stack, toast }
    }

    const pauses: [string, string][] = [
      ['mouseenter', 'mouseleave'],
      ['focusin', 'focusout'],
    ]
    for (const elapsed of [0, 1, 1999, 4500, 7999]) {
      for (const [enter, leave] of pauses) {
        for (const overlap of [false, true]) {
          const { toast, stack } = bootWithDraft()
          const emit = (event: string) => toast.listeners.get(event)?.({})
          const [second, resume] = defined(
            pauses.find(([name]) => name !== enter),
            '另一种暂停事件',
          )
          vi.advanceTimersByTime(elapsed)
          emit(enter)
          if (overlap) emit(second)
          vi.advanceTimersByTime(12_000)
          emit(leave)
          if (overlap) {
            vi.advanceTimersByTime(12_000)
            emit(resume)
          }
          vi.advanceTimersByTime(7999 - elapsed)
          expect(stack.find('kxed-draft-restored-toast'), JSON.stringify({ elapsed, enter, overlap })).toBe(toast)
          vi.advanceTimersByTime(1)
          expect(stack.find('kxed-draft-restored-toast')).toBe(null)
        }
      }
    }
    expect(TOAST_DURATION_MS).toBe(8000)
  } finally {
    vi.useRealTimers()
    vi.stubGlobal('HTMLInputElement', prevInput)
    vi.stubGlobal('Event', prevEvent)
  }
})
