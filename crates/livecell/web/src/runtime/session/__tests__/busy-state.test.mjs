import { expect, it } from 'vite-plus/test'
import { BusyState } from '../busy-state'

class FakeForm {
  dataset = {}
  attributes = new Map()

  getAttribute(name) {
    return this.attributes.has(name) ? this.attributes.get(name) : null
  }

  setAttribute(name, value) {
    this.attributes.set(name, String(value))
  }
}

class FakeButton extends FakeForm {
  constructor(disabled, ariaDisabled = null) {
    super()
    this.disabled = disabled
    this.dataset = { livecellLoading: 'slot-marker' }
    if (ariaDisabled !== null) this.attributes.set('aria-disabled', ariaDisabled)
  }

  removeAttribute(name) {
    this.attributes.delete(name)
  }
}

it('忙碌中的按钮不置 disabled，改用 aria-busy 与 aria-disabled 表示', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const enabled = new FakeButton(false)
  const disabled = new FakeButton(true)

  busy.set(enabled, true)
  busy.set(disabled, true)
  expect(enabled.disabled).toBe(false)
  expect(disabled.disabled).toBe(true)
  expect(enabled.dataset.livecellLoading).toBe('slot-marker')
  expect(enabled.dataset.kxedBusy).toBe('true')
  expect(enabled.getAttribute('aria-busy')).toBe('true')
  expect(enabled.getAttribute('aria-disabled')).toBe('true')

  busy.set(enabled, false)
  busy.set(disabled, false)
  expect(enabled.disabled).toBe(false)
  expect(disabled.disabled).toBe(true)
  expect(enabled.dataset.kxedBusy).toBe('false')
  expect(enabled.getAttribute('aria-busy')).toBe('false')
  expect(enabled.getAttribute('aria-disabled')).toBe(null)
})

it('服务端声明的 aria-disabled 经过一轮忙碌后保持原值', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const declared = new FakeButton(false, 'false')

  busy.set(declared, true)
  busy.set(declared, true)
  expect(declared.getAttribute('aria-disabled')).toBe('true')
  busy.set(declared, false)
  expect(declared.getAttribute('aria-disabled')).toBe('false')
  busy.set(declared, false)
  expect(declared.getAttribute('aria-disabled')).toBe('false')
})

// morph 按服务端 HTML 同步属性：忙碌标记被抹掉，aria-disabled 换成服务端本次渲染的值。
function morphFromServer(button, ariaDisabled) {
  delete button.dataset.kxedBusy
  button.removeAttribute('aria-busy')
  if (ariaDisabled === null) button.removeAttribute('aria-disabled')
  else button.setAttribute('aria-disabled', ariaDisabled)
}

it('命令执行期间服务端渲染出的 aria-disabled，解除忙碌后保留', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const button = new FakeButton(false)

  busy.set(button, true)
  morphFromServer(button, 'true')
  busy.set(button, false)
  expect(button.getAttribute('aria-disabled')).toBe('true')
  expect(button.getAttribute('aria-busy')).toBe('false')
  expect(button.dataset.kxedBusy).toBe('false')
})

it('命令执行期间服务端移除的 aria-disabled，解除忙碌后不恢复', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const button = new FakeButton(false, 'true')

  busy.set(button, true)
  morphFromServer(button, null)
  busy.set(button, false)
  expect(button.getAttribute('aria-disabled')).toBe(null)

  busy.set(button, true)
  expect(button.getAttribute('aria-disabled')).toBe('true')
  busy.set(button, false)
  expect(button.getAttribute('aria-disabled')).toBe(null)
})

it('非按钮目标只加 aria-busy，不加 aria-disabled', () => {
  globalThis.HTMLButtonElement = FakeButton
  const busy = new BusyState()
  const form = new FakeForm()

  busy.set(form, true)
  expect(form.getAttribute('aria-busy')).toBe('true')
  expect(form.getAttribute('aria-disabled')).toBe(null)
  expect(form.dataset.kxedBusy).toBe('true')
})
