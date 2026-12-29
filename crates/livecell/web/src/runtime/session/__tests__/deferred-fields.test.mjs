import { afterEach, expect, it, vi } from 'vite-plus/test'
import { KxedInteractions } from '../interactions'
import { KxedHooks } from '#runtime/behavior/hooks'

// 只实现批次收集用到的 DOM 面：按 tag 与 data 属性匹配选择器、祖先查找、子树查询与控件的当前值和渲染值。
const camel = (name) => name.replace(/-([a-z])/g, (_, letter) => letter.toUpperCase())

class Node {
  constructor(dataset = {}, parent = null, tag = 'div') {
    this.dataset = dataset
    this.nodeType = 1
    this.tagName = tag.toUpperCase()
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

// 对话框节点只需要属性、子节点与按 class 查找。
class Shell {
  constructor() {
    this.children = []
    this.attributes = {}
  }
  setAttribute(name, value) {
    this.attributes[name] = value
  }
  append(...children) {
    this.children.push(...children)
  }
  addEventListener() {}
  focus() {}
  showModal() {}
  find(className) {
    for (const child of this.children) {
      if (String(child.className).split(' ').includes(className)) return child
      const nested = child.find?.(className)
      if (nested) return nested
    }
    return null
  }
}

function setup(limits) {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  const listeners = new Map()
  const calls = []
  const errors = []
  const body = new Shell()
  vi.stubGlobal('Element', Node)
  vi.stubGlobal('HTMLElement', Node)
  vi.stubGlobal('HTMLInputElement', Control)
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal(
    'CustomEvent',
    class {
      constructor(type, options = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('document', { body, addEventListener: (name, handler) => listeners.set(name, handler), createElement: () => new Shell(), querySelector: () => null, querySelectorAll: () => [] })
  vi.stubGlobal('window', { location: { origin: 'http://example.test' }, dispatchEvent: (event) => (event.type === 'livecell:error' && errors.push(event.detail), true), setTimeout, clearTimeout })
  const interactions = new KxedInteractions({ currentPage: () => 'page-a', call: (...args) => (calls.push(args), Promise.resolve()), update: () => Promise.resolve() })
  if (limits) interactions.limits = limits
  interactions.start()
  const fire = (name, target) => listeners.get(name)({ target, button: 0, defaultPrevented: false, preventDefault() {} })
  return { calls, errors, body, interactions, fire }
}

const settled = async () => {
  await Promise.resolve()
  await Promise.resolve()
}

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

// recovery 开启时非 live 控件另带 data-livecell-restore，收集只认 bind，两种渲染结果相同。
for (const recovery of [false, true]) {
  it(`点击保存时改过的非 live 字段随 live 字段一起带上（recovery ${recovery ? '开启' : '关闭'}）`, () => {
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

    expect(calls.length).toBe(1)
    expect(calls[0][0]).toBe('$resource.save')
    expect(calls[0][4]).toStrictEqual([
      { path: 'field:reference', value: 'ORD-7' },
      { path: 'field:amount', value: '999' },
      { path: 'field:plan', value: 'b' },
      { path: 'field:title', value: 'Desk' },
    ])
  })
}

it('隐藏值载体见过 input 事件后才发送，表单限定批次范围', () => {
  const { calls, fire } = setup()
  const page = new Node({ livecellPage: 'page-a' })
  const outside = new Control({ livecellBind: 'field:search' }, page)
  const form = new Node({ livecellSubmit: 'save' }, page, 'form')
  const body = new Control({ livecellBind: 'field:body' }, form, { type: 'hidden' })
  const submit = new Node({ livecellClick: 'save' }, form, 'button')
  outside.value = 'typed elsewhere'

  fire('click', submit)
  expect(calls[0][4]).toStrictEqual([])

  body.value = '<p>Rich</p>'
  body.defaultValue = body.value
  fire('input', body)
  fire('click', submit)
  expect(calls[1][4]).toStrictEqual([{ path: 'field:body', value: '<p>Rich</p>' }])
})

it('两个控件绑定同一路径时发送用户编辑过的那个', () => {
  const { calls, fire } = setup()
  const page = new Node({ livecellPage: 'page-a' })
  new Control({ livecellBind: 'field:day' }, page, { value: '2026-01-01' })
  const panel = new Control({ livecellBind: 'field:day' }, page, { value: '2026-01-01' })
  const search = new Node({ livecellClick: 'search' }, page, 'button')

  panel.value = '2026-02-02'
  fire('click', search)
  expect(calls[0][4]).toStrictEqual([{ path: 'field:day', value: '2026-02-02' }])
})

it('morph 保留改过的非 live 隐藏值，其余照常打补丁', () => {
  const { fire } = setup()
  let options
  vi.stubGlobal('CustomEvent', class {})
  window.Kxed = { patchDomTree: (element, _html, value) => ((options = value), element) }
  new KxedHooks().morph('page-a', {}, '<main></main>')
  const page = new Node({ livecellPage: 'page-a' })
  const body = new Control({ livecellBind: 'field:body' }, page, { type: 'hidden' })
  const untouched = new Control({ livecellBind: 'field:tags' }, page, { type: 'hidden' })
  const live = new Control({ livecellBind: 'field:topic', livecellModel: 'field:topic' }, page, { type: 'hidden' })
  body.value = '<div>Rich</div>'
  for (const control of [body, live]) fire('input', control)
  const patch = (from) => {
    const to = { attributes: {}, setAttribute: (name, value) => (to.attributes[name] = value) }
    options.updating(
      from,
      to,
      () => {},
      () => {},
    )
    return to.attributes.value
  }

  expect(patch(body)).toBe('<div>Rich</div>')
  expect(patch(untouched)).toBe(undefined)
  expect(patch(live)).toBe(undefined)
})

it('批次超过操作数上限时，字段更新按顺序排在动作之前交出', () => {
  const { calls, errors, fire } = setup({ operations: 3, requestBytes: 48 * 1024 })
  const page = new Node({ livecellPage: 'page-a' })
  for (const path of ['field:a', 'field:b', 'field:c']) new Control({ livecellBind: path }, page).value = 'changed'
  const title = new Control({ livecellModel: 'field:title', livecellDebounce: '200' }, page)
  title.value = 'Desk'
  fire('input', title)
  fire('click', new Node({ livecellClick: 'save', livecellParams: '[7]' }, page, 'button'))

  expect(errors.length).toBe(0)
  expect(calls.length).toBe(1)
  const [method, , params, , own, , ahead] = calls[0]
  expect([method, params, own]).toStrictEqual(['save', [7], []])
  const changed = ['field:a', 'field:b', 'field:c'].map((path) => ({ path, value: 'changed' }))
  expect(ahead).toStrictEqual([changed, [{ path: 'field:title', value: 'Desk' }]])
})

it('单条更新超过字节上限时什么都不发，保留待发的 live 值并显示表单文案', () => {
  const { calls, errors, body, interactions, fire } = setup({ operations: 128, requestBytes: 256 })
  const page = new Node({ livecellPage: 'page-a' })
  const form = new Node({ livecellLimitTitle: 'Too many changes', livecellLimitMessage: 'Save in parts.', livecellLimitDismiss: 'OK' }, page, 'form')
  const note = '长'.repeat(100)
  new Control({ livecellBind: 'field:note' }, form).value = note
  const title = new Control({ livecellModel: 'field:title', livecellDebounce: '200' }, form)
  const save = new Node({ livecellClick: 'save' }, form, 'button')
  title.value = 'Desk'
  fire('input', title)
  fire('click', save)

  expect(calls.length).toBe(0)
  expect(errors[0].message).toMatch(/3 operations and \d+ bytes/)
  const dialog = body.children[0]
  expect(dialog.id).toBe('lc-livecell-limit')
  expect(dialog.find('kxed-modal-heading').textContent).toBe('Too many changes')
  expect(dialog.find('kxed-modal-description').textContent).toBe('Save in parts.')
  expect(dialog.find('kxed-modal-footer').children[0].textContent).toBe('OK')

  interactions.limits = { operations: 128, requestBytes: 48 * 1024 }
  fire('click', save)
  expect(calls[0][4]).toStrictEqual([
    { path: 'field:note', value: note },
    { path: 'field:title', value: 'Desk' },
  ])
})

const microtasks = async () => {
  for (let index = 0; index < 10; index += 1) await Promise.resolve()
}

// 应用调低的上限从第一批起生效：首屏就开始取 capability，取到之前的动作批次等它的结论，连点只排一次。
it('首个批次等公布的上限到达，按应用调低的上限处理', async () => {
  const { calls, errors, body, interactions, fire } = setup()
  let publish
  interactions.fetchLimits(() => new Promise((resolve) => (publish = resolve)))
  const page = new Node({ livecellPage: 'page-a' })
  for (const path of ['field:a', 'field:b', 'field:c']) new Control({ livecellBind: path }, page).value = 'changed'
  const save = new Node({ livecellClick: 'save' }, page, 'button')
  fire('click', save)
  fire('click', save)
  await microtasks()
  expect(calls.length).toBe(0)
  expect(body.children.length).toBe(0)

  publish({ operations: 3, requestBytes: 48 * 1024 })
  await microtasks()
  expect(errors.length).toBe(0)
  expect(calls.length).toBe(1)
  expect(calls[0][6].map((batch) => batch.map((update) => update.path))).toStrictEqual([['field:a', 'field:b', 'field:c']])
})

it('capability 获取失败时按默认上限放行等待中的批次，之后不再等它', async () => {
  const { calls, interactions, fire } = setup()
  interactions.fetchLimits(() => Promise.reject(new Error('capabilities unavailable')))
  const page = new Node({ livecellPage: 'page-a' })
  new Control({ livecellBind: 'field:a' }, page).value = 'changed'
  const save = new Node({ livecellClick: 'save' }, page, 'button')
  fire('click', save)
  expect(calls.length).toBe(0)
  await microtasks()
  expect(calls.length).toBe(1)
  fire('click', save)
  expect(calls.length).toBe(2)
})

it('收到成功回执后不再重发已送达的隐藏载体，再次改动才重发', async () => {
  const { calls, fire } = setup()
  const page = new Node({ livecellPage: 'page-a' })
  const body = new Control({ livecellBind: 'field:body' }, page, { type: 'hidden' })
  const save = new Node({ livecellClick: 'save' }, page, 'button')
  // hidden 控件的 value 与 value 属性是同一个值，替身同时写两边。
  const write = (value) => {
    body.value = value
    body.defaultValue = value
  }
  write('<p>One</p>')
  fire('input', body)
  fire('click', save)
  expect(calls[0][4]).toStrictEqual([{ path: 'field:body', value: '<p>One</p>' }])
  await settled()
  fire('click', save)
  expect(calls[1][4]).toStrictEqual([])

  write('<p>Two</p>')
  fire('input', body)
  fire('click', save)
  write('<p>Three</p>')
  await settled()
  fire('click', save)
  expect(calls[3][4]).toStrictEqual([{ path: 'field:body', value: '<p>Three</p>' }])
})

it('Portal 里带 validate scope 的弹窗点击保存时带上改过的非 live 字段', () => {
  const { calls, fire } = setup()
  const page = new Node({ livecellPage: 'page-a' })
  new Control({ livecellBind: 'field:outside' }, page).value = 'ignored'
  const portal = new Node({ kxedPortal: '' })
  const other = new Node({ livecellValidateScope: '' }, portal)
  new Control({ livecellBind: 'field:title' }, other).value = 'unrelated'
  const fields = ['field:title', 'field:note', 'field:code']
  for (const depth of [0, 1, 3]) {
    for (let mask = 0; mask < 1 << fields.length; mask++) {
      const modal = new Node({ livecellValidateScope: '' }, portal)
      const expected = []
      for (const [i, path] of fields.entries()) {
        const field = new Control({ livecellBind: path }, modal, { value: 'initial' })
        if (mask & (1 << i)) {
          field.value = i === 0 ? 'New Group' : 'changed'
          expected.push({ path, value: field.value })
        }
      }
      let footer = modal
      for (let i = 0; i < depth; i++) footer = new Node({}, footer)
      fire('click', new Node({ livecellClick: 'save_modal' }, footer, 'button'))
      expect(calls.length).toBe(1)
      const call = calls.pop()
      expect(call[0]).toBe('save_modal')
      expect(call[4], `depth=${depth} mask=${mask}`).toStrictEqual(expected)
    }
  }
})
