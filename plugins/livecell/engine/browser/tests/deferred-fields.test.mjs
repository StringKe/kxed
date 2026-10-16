import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { KxedInteractions } from '../dom/interactions.ts'
import { KxedHooks } from '../extensions/hooks.ts'

// 只实现批次收集用到的 DOM 面：按 tag 与 data 属性匹配选择器、祖先查找、子树查询与控件的当前值和渲染值。
const camel = (name) => name.replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())

class Node {
  constructor(dataset = {}, parent = null, tag = 'div') {
    this.dataset = dataset
    this.parentElement = parent
    this.tag = tag
    this.children = []
    this.isConnected = true
    parent?.children.push(this)
  }
  matches(selector) {
    return selector.split(',').some((part) => {
      const [, tag, type, data] = part.trim().match(/^(\w+)?(?:\[type="(\w+)"\])?(?:\[data-([\w-]+)\])?$/) || []
      if (tag && tag !== this.tag) return false
      if (type && type !== this.type) return false
      return data === undefined ? Boolean(tag) : this.dataset[camel(data)] !== undefined
    })
  }
  closest(selector) {
    for (let element = this; element; element = element.parentElement) if (element.matches(selector)) return element
    return null
  }
  querySelectorAll(selector) {
    const found = []
    const walk = (node) => {
      for (const child of node.children) {
        if (child.matches(selector)) found.push(child)
        walk(child)
      }
    }
    walk(this)
    return found
  }
}

class Control extends Node {
  constructor(dataset, parent, { type = 'text', value = '', checked = false } = {}) {
    super(dataset, parent, 'input')
    this.type = type
    this.value = value
    this.defaultValue = value
    this.checked = checked
    this.defaultChecked = checked
    this.disabled = false
  }
}

function setup() {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  const listeners = new Map()
  const calls = []
  vi.stubGlobal('Element', Node)
  vi.stubGlobal('HTMLElement', Node)
  vi.stubGlobal('HTMLInputElement', Control)
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal('document', { addEventListener: (name, handler) => listeners.set(name, handler) })
  vi.stubGlobal('window', { location: { origin: 'http://example.test' }, dispatchEvent: () => true, setTimeout, clearTimeout })
  new KxedInteractions({ currentPage: () => 'page-a', call: (...args) => (calls.push(args), Promise.resolve()), update: () => Promise.resolve() }).start()
  const fire = (name, target) => listeners.get(name)({ target, button: 0, defaultPrevented: false, preventDefault() {} })
  return { calls, fire }
}

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

// recovery 开启时非 live 控件另带 data-livecell-restore，收集只认 bind，两种渲染结果相同。
for (const recovery of [false, true]) {
  test(`a save click carries changed non-live fields beside live ones (recovery ${recovery ? 'on' : 'off'})`, () => {
    const { calls, fire } = setup()
    const page = new Node({ livecellPage: 'page-a' })
    const bind = (path) => (recovery ? { livecellBind: path, livecellRestore: path } : { livecellBind: path })
    const reference = new Control(bind('field:reference'), page)
    const amount = new Control(bind('field:amount'), page, { value: '12' })
    new Control(bind('field:note'), page, { value: 'kept' })
    const locked = new Control(bind('field:owner'), page, { value: 'a' })
    const group = new Node({ livecellField: 'plan' }, page)
    new Control(bind('field:plan'), group, { type: 'radio', value: 'a', checked: true })
    const pro = new Control(bind('field:plan'), group, { type: 'radio', value: 'b' })
    const title = new Control({ livecellModel: 'field:title', livecellDebounce: '200' }, page)
    const save = new Node({ livecellClick: '$resource.save' }, page, 'button')

    reference.value = 'ORD-7'
    amount.value = '999'
    locked.value = 'b'
    locked.disabled = true
    group.children[0].checked = false
    pro.checked = true
    title.value = 'Desk'
    fire('input', title)
    fire('click', save)

    assert.equal(calls.length, 1)
    assert.equal(calls[0][0], '$resource.save')
    assert.deepEqual(calls[0][4], [
      { path: 'field:reference', value: 'ORD-7' },
      { path: 'field:amount', value: '999' },
      { path: 'field:plan', value: 'b' },
      { path: 'field:title', value: 'Desk' },
    ])
  })
}

test('a hidden value carrier is sent once its input event was seen, and a form scopes the batch', () => {
  const { calls, fire } = setup()
  const page = new Node({ livecellPage: 'page-a' })
  const outside = new Control({ livecellBind: 'field:search' }, page)
  const form = new Node({ livecellSubmit: 'save' }, page, 'form')
  const body = new Control({ livecellBind: 'field:body' }, form, { type: 'hidden' })
  const submit = new Node({ livecellClick: 'save' }, form, 'button')
  outside.value = 'typed elsewhere'

  fire('click', submit)
  assert.deepEqual(calls[0][4], [])

  body.value = '<p>Rich</p>'
  body.defaultValue = body.value
  fire('input', body)
  fire('click', submit)
  assert.deepEqual(calls[1][4], [{ path: 'field:body', value: '<p>Rich</p>' }])
})

test('a morph keeps a touched non-live hidden value and the trix-editor content, and patches the rest', () => {
  const { fire } = setup()
  let options
  vi.stubGlobal('CustomEvent', class {})
  window.Alpine = { morph: (_element, _html, value) => (options = value) }
  new KxedHooks().morph('page-a', {}, '<main></main>')
  const page = new Node({ livecellPage: 'page-a' })
  const body = new Control({ livecellBind: 'field:body' }, page, { type: 'hidden' })
  const untouched = new Control({ livecellBind: 'field:tags' }, page, { type: 'hidden' })
  const live = new Control({ livecellBind: 'field:topic', livecellModel: 'field:topic' }, page, { type: 'hidden' })
  body.value = '<div>Rich</div>'
  for (const control of [body, live]) fire('input', control)
  const patch = (from) => {
    const to = { attributes: {}, setAttribute: (name, value) => (to.attributes[name] = value) }
    let children = true
    options.updating(
      from,
      to,
      () => {},
      () => {},
      () => (children = false),
    )
    return { value: to.attributes.value, children }
  }

  assert.deepEqual(patch(body), { value: '<div>Rich</div>', children: true })
  assert.deepEqual(patch(untouched), { value: undefined, children: true })
  assert.deepEqual(patch(live), { value: undefined, children: true })
  assert.deepEqual(patch({ nodeName: 'TRIX-EDITOR' }), { value: undefined, children: false })
})
