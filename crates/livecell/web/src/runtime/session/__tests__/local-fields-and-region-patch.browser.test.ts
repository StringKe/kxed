import { afterAll, beforeAll, expect, it, vi } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { KxedHooks } from '#runtime/behavior/hooks'
import { isLocalChoiceField } from '#runtime/dom/local-fields'
import { OptimisticFields } from '../optimistic'
import { KxedViewPatcher } from '#runtime/dom/view-patcher'
import { fake } from '#tests/fake'
import { launchBrowser, openPage } from '#tests/real-browser'

type ProbeWindow = typeof window & { __kxedPatchDesyncCount: number }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

interface FakeNode {
  nodeType: number
  tagName: string
  id: string
  attributes: never[]
  children: FakeNode[]
  childNodes: FakeNode[]
  parentNode: FakeNode | null
  parentElement: FakeNode | null
  isConnected: boolean
  dataset: Record<string, string>
  _fragment?: boolean
  getAttribute: (name: string) => string | null
  setAttribute: (name: string, value: string) => void
  hasAttribute: (name: string) => boolean
  removeAttribute: (name: string) => void
  remove: () => void
  insertBefore: (node: FakeNode, ref: FakeNode | null) => void
  contains: (node: unknown) => boolean
  querySelectorAll: (selector: string) => FakeNode[]
  querySelector: (selector: string) => FakeNode | null
}

it('RegionPatch、RegionInsert、RegionRemove、RegionMove 只更新最小区域，key 缺失或重复时拒绝应用', () => {
  const created: FakeNode[] = []
  function makeEl(tag: string, attrs: Record<string, string> = {}, children: FakeNode[] = []) {
    const attrMap = new Map(Object.entries(attrs))
    const el: FakeNode = {
      nodeType: 1,
      tagName: tag.toUpperCase(),
      id: attrs['id'] ?? '',
      attributes: [],
      children: [...children],
      childNodes: [...children],
      parentNode: null,
      parentElement: null,
      isConnected: true,
      dataset: {},
      getAttribute(name) {
        return attrMap.get(name) ?? null
      },
      setAttribute(name, value) {
        attrMap.set(name, String(value))
        if (name === 'id') el.id = String(value)
      },
      hasAttribute(name) {
        return attrMap.has(name)
      },
      removeAttribute(name) {
        attrMap.delete(name)
      },
      remove() {
        if (!el.parentElement) return
        el.parentElement.children = el.parentElement.children.filter((c) => c !== el)
        el.parentElement.childNodes = el.parentElement.childNodes.filter((c) => c !== el)
        el.parentNode = null
        el.parentElement = null
      },
      insertBefore(node, ref) {
        const list = node._fragment ? node.children : [node]
        for (const item of list) {
          item.parentNode = el
          item.parentElement = el
          const idx = ref ? el.children.indexOf(ref) : -1
          if (idx >= 0) {
            el.children.splice(idx, 0, item)
            el.childNodes.splice(idx, 0, item)
          } else {
            el.children.push(item)
            el.childNodes.push(item)
          }
        }
      },
      contains(node) {
        if (node === el) return true
        return el.children.some((c) => c.contains(node))
      },
      querySelectorAll(selector) {
        const out: FakeNode[] = []
        const visit = (node: FakeNode) => {
          for (const child of node.children) {
            if (matchesSelector(child, selector)) out.push(child)
            visit(child)
          }
        }
        visit(el)
        return out
      },
      querySelector(selector) {
        return el.querySelectorAll(selector)[0] ?? null
      },
    }
    for (const c of el.children) {
      c.parentNode = el
      c.parentElement = el
    }
    created.push(el)
    return el
  }

  function matchesSelector(el: FakeNode, selector: string) {
    const idMatch = selector.match(/^\[id="(.+)"\]$/)
    if (idMatch) return el.id === idMatch[1]
    const keyMatch = selector.match(/\[data-livecell-key="([^"]+)"\]/)
    if (keyMatch) return el.getAttribute('data-livecell-key') === keyMatch[1] || el.getAttribute('data-kx-key') === keyMatch[1]
    return false
  }

  const fieldA = makeEl('div', { 'data-livecell-key': 'field:a' })
  const dup1 = makeEl('div', { 'data-livecell-key': 'dup' })
  const dup2 = makeEl('div', { 'data-livecell-key': 'dup' })
  const root = makeEl('div', { id: 'lc-p1' }, [fieldA, dup1, dup2])

  const probe = { __kxedPatchDesyncCount: 0 }
  vi.stubGlobal('window', probe)
  vi.stubGlobal('document', {
    documentElement: root,
    addEventListener() {},
    querySelector: () => null,
  })

  const patcher = new KxedViewPatcher(fake<Element>(root), { initialSeq: 0 })

  // Duplicate key must fail closed and increment desync counter
  const dupRes = patcher.applyFrame({
    base_seq: 0,
    next_seq: 1,
    templates: [],
    ops: [{ RegionRemove: { target: 'key:dup' } }],
  })
  expect(dupRes.ok).toBe(false)
  expect(probe.__kxedPatchDesyncCount).toBe(1)

  // Reset patcher and verify unique RegionRemove succeeds with 0 additional desyncs
  const patcher2 = new KxedViewPatcher(fake<Element>(root), { initialSeq: 0 })
  const okRes = patcher2.applyFrame({
    base_seq: 0,
    next_seq: 1,
    templates: [],
    ops: [{ RegionRemove: { target: 'key:field:a' } }],
  })
  expect(okRes.ok).toBe(true)
  expect(root.children.includes(fieldA)).toBe(false)
  expect(probe.__kxedPatchDesyncCount).toBe(1)
})

it('isLocalChoiceField 读取 data-livecell-local 脚本，只匹配完全相同的路径', () => {
  const script = { textContent: JSON.stringify(['role_ids', '$modal:foo.bar']) }
  const root = {
    querySelector(sel: string) {
      return sel.includes('data-livecell-local') ? script : null
    },
  }
  const anchor = fake<Element>({
    closest(sel: string) {
      return sel === '[data-livecell-page]' ? root : null
    },
  })
  expect(isLocalChoiceField(anchor, 'role_ids')).toBe(true)
  expect(isLocalChoiceField(anchor, '$modal:foo.bar')).toBe(true)
  expect(isLocalChoiceField(anchor, 'role_ids_other')).toBe(false)
  expect(isLocalChoiceField(anchor, '')).toBe(false)
})

interface FakeScope {
  _nodes: Set<unknown>
  contains: (el: unknown) => boolean
  setAttribute: () => void
  querySelectorAll: () => Element[]
}

function makeLocalHarness(initial: Record<string, string> = {}) {
  const values = new Map(Object.entries(initial))
  const carriersByPath = new Map<string, object[]>()
  const makeCarrier = (path: string, scopeEl: FakeScope | null = null) => {
    const carrier = {
      tagName: 'INPUT',
      type: 'hidden',
      value: String(values.get(path) ?? ''),
      dataset: { livecellBind: `field:${path}` },
      closest: (selector: string): unknown => (selector === '.kxed-drawer-body' ? null : scopeEl),
      dispatchEvent() {},
    }
    if (scopeEl) scopeEl._nodes.add(carrier)
    carriersByPath.set(path, [carrier])
    return carrier
  }
  const makeScope = (): FakeScope => {
    const nodes = new Set<unknown>()
    return { _nodes: nodes, contains: (el) => nodes.has(el), setAttribute() {}, querySelectorAll: () => [] }
  }
  const store = fake<ConstructorParameters<typeof OptimisticFields>[0]>({
    get: (path: string) => values.get(path),
    carriers: (path: string) => carriersByPath.get(path) ?? [],
    bump() {},
  })
  const hooks = new KxedHooks()
  const optimistic = new OptimisticFields(store)
  optimistic.start(hooks)
  vi.stubGlobal('window', { dispatchEvent() {} })
  vi.stubGlobal('document', {
    querySelectorAll: () => [],
    addEventListener() {},
  })
  const trigger = fake<HTMLElement>({ dataset: {}, closest: () => null, getAttribute: () => null })
  return { values, carriersByPath, makeCarrier, makeScope, hooks, optimistic, trigger }
}

it('重置、保存并新建、关闭弹窗后打开第二条记录时，本地选中值让位于服务端响应', () => {
  const { values, carriersByPath, makeCarrier, hooks, optimistic, trigger } = makeLocalHarness({
    role: 'init',
    '$modal:edit.role': 'r1_init',
  })
  const roleCarrier = makeCarrier('role')
  const modalCarrier = makeCarrier('$modal:edit.role')

  // 1) User selects 'picked', then triggers Reset/Save-and-New: tag.respond() runs BEFORE morph.updated
  optimistic.applyLocalField(trigger, '$field.select', ['role', 'picked'])
  values.set('role', 'picked')
  const sent = optimistic.pendingLocalUpdates()
  const tag = optimistic.attachLocalBatch(sent)
  // Server responds with reset/empty value: respond() fires BEFORE morph.updated
  tag.respond()
  values.set('role', 'server_reset')
  roleCarrier.value = 'server_reset'
  hooks.emit('morph.updated', { el: roleCarrier })
  expect(roleCarrier.value, '服务端重置或保存并新建后的值不能被过期的本地选择覆盖').toBe('server_reset')
  expect(optimistic.pendingLocalUpdates().some((u) => u.path === 'field:role')).toBe(false)

  // 2) Record 1 modal selection -> modal closed (Cancel/X/Esc/backdrop removes modal carrier) -> Record 2 opens with same path
  optimistic.applyLocalField(trigger, '$field.select', ['$modal:edit.role', 'r1_picked'])
  values.set('$modal:edit.role', 'r1_picked')
  // Modal closes: server morph removes modal panel so carrier is gone
  carriersByPath.set('$modal:edit.role', [])
  hooks.emit('morph.updated', { el: {} })
  // Record 2 opens with same modal field path and its own server value 'r2_server'
  modalCarrier.value = 'r2_server'
  values.set('$modal:edit.role', 'r2_server')
  carriersByPath.set('$modal:edit.role', [modalCarrier])
  hooks.emit('morph.updated', { el: modalCarrier })
  expect(modalCarrier.value, '第二条记录的弹窗显示自己的值，不是第一条过期的本地选择').toBe('r2_server')
  expect(optimistic.pendingLocalUpdates().some((u) => u.path === 'field:$modal:edit.role')).toBe(false)
})

it('抽屉弹窗的正文换了键后丢弃旧的本地选择，键没变的重绘照旧保留', () => {
  const path = '$modal:edit.role'
  const { values, makeCarrier, hooks, optimistic, trigger } = makeLocalHarness({ [path]: 'server' })
  const body = { dataset: { livecellKey: 'drawer-body:edit:0' } }
  const carrier = makeCarrier(path)
  carrier.closest = (selector) => (selector === '.kxed-drawer-body' ? body : null)
  optimistic.applyLocalField(trigger, '$field.select', [path, 'picked'])
  values.set(path, 'picked')

  carrier.value = 'server'
  hooks.emit('morph.updated', { el: carrier })
  expect(carrier.value).toBe('picked')

  body.dataset.livecellKey = 'drawer-body:edit:1'
  carrier.value = 'server'
  values.set(path, 'server')
  hooks.emit('morph.updated', { el: carrier })
  expect(carrier.value, '关闭后清空的抽屉不能写回取消掉的选择').toBe('server')
  expect(optimistic.pendingLocalUpdates()).toStrictEqual([])
})

it('先前命令返回时保留在途的本地重新选择，pendingLocalUpdates 按表单范围收集', () => {
  const { values, makeCarrier, makeScope, hooks, optimistic, trigger } = makeLocalHarness({
    a: 'init',
    b: 'init',
  })
  const formA = makeScope()
  const formB = makeScope()
  const carrierA = makeCarrier('a', formA)
  makeCarrier('b', formB)

  // Select A1 in formA, select B1 in formB
  optimistic.applyLocalField(trigger, '$field.select', ['a', 'A1'])
  values.set('a', 'A1')
  optimistic.applyLocalField(trigger, '$field.select', ['b', 'B1'])
  values.set('b', 'B1')

  // Scope isolation: formA only collects 'field:a', never 'field:b'
  const scopedA = optimistic.pendingLocalUpdates(fake<Element>(formA))
  expect(scopedA).toStrictEqual([{ path: 'field:a', value: 'A1' }])

  // Send batch with A1; BEFORE response arrives, user re-selects A2
  const tag = optimistic.attachLocalBatch(scopedA)
  optimistic.applyLocalField(trigger, '$field.select', ['a', 'A2'])
  values.set('a', 'A2')

  // Response for A1 arrives: respond() + morph (server still has A1) + confirmLocal(scopedA)
  tag.respond()
  carrierA.value = 'A1'
  hooks.emit('morph.updated', { el: carrierA })
  optimistic.confirmLocal(scopedA)

  // A2 must be preserved, NOT wiped back to A1!
  expect(carrierA.value, '在途的重新选择 A2 不能被 A1 的响应冲掉').toBe('A2')
  expect(optimistic.pendingLocalUpdates(fake<Element>(formA))).toStrictEqual([{ path: 'field:a', value: 'A2' }])
})

it('本地点选之后控件又被改值时，更新后还原的是最后的值与文字；改回点选前的值就不再有本地改动', async () => {
  const option = (value: string) => `<button id="${value}" type="button" role="option" aria-selected="false" data-livecell-click="$field.select" data-livecell-params='["role","${value}"]' data-livecell-label="${value.toUpperCase()}">${value}</button>`
  const field = (value: string) => `<form id="f"><input id="role" type="text" hidden data-livecell-bind="field:role" value="${value}"><span id="label" data-livecell-selected-label="role">${value.toUpperCase()}</span>${['a', 'b', 'c'].map(option).join('')}</form>`
  const { page, close } = await openPage(browser, `<main id="lc-p1" data-livecell-page="p1">${field('a')}<script type="application/json" data-livecell-local>["role"]</script></main>`)
  try {
    // edit 模拟组件改完载体派发事件，set 走 `$set`；两者之后都用服务端仍是 a 的整段表单更新。
    const after = (how: 'edit' | 'set', value: string) =>
      page.evaluate(
        ([way, next, html]) => {
          const carrier = window.element<HTMLInputElement>('#role')
          window.element('#label').textContent = next.toUpperCase()
          if (way === 'set') window.$kxed?.fields.set('role', next)
          else {
            carrier.value = next
            carrier.dispatchEvent(new Event('input', { bubbles: true }))
          }
          window.kxedHooks.morph('p1', window.element('#f'), html)
          return [window.element<HTMLInputElement>('#role').value, window.element('#label').textContent, [...document.querySelectorAll('[aria-selected="true"]')].map((element) => element.id)]
        },
        [how, value, field('a')] as const,
      )
    await page.click('#b')
    expect(await after('edit', 'c')).toStrictEqual(['c', 'C', ['c']])
    expect(await after('set', 'b')).toStrictEqual(['b', 'B', ['b']])
    expect(await after('edit', 'a')).toStrictEqual(['a', 'A', []])
  } finally {
    await close()
  }
})

it('真实 Chromium 中同一帧的 RegionRemove、RegionMove、RegionInsert 全部应用，desync 为 0', async () => {
  const { page, close } = await openPage(browser, `<div id="lc-p1"><table id="tbl"><tbody id="tb"><tr data-livecell-key="r1"><td>1</td></tr><tr data-livecell-key="r2"><td>2</td></tr><tr data-livecell-key="r3"><td>3</td></tr></tbody></table></div>`)
  try {
    const res = await page.evaluate(() => {
      const root = window.element('#lc-p1')
      const probe = window as ProbeWindow
      probe.__kxedPatchDesyncCount = 0
      const patcher = window.defined(window.Kxed?.viewPatcher)(root)
      const result = patcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [
          { RegionRemove: { target: 'key:r2' } },
          { RegionMove: { parent: 'id:tb', target: 'key:r1', before: null } },
          { RegionMove: { parent: 'id:tb', target: 'key:r3', before: 'key:r1' } },
          { RegionInsert: { parent: 'id:tb', before: 'key:r1', html: '<tr data-livecell-key="r4"><td>4</td></tr>' } },
          { RegionInsert: { parent: 'id:tb', before: null, html: '<tr data-livecell-key="r5"><td>5</td></tr>' } },
        ],
      })
      const order = [...document.querySelectorAll('#tb tr')].map((tr) => tr.getAttribute('data-livecell-key'))
      return { ok: result.ok, order, desync: probe.__kxedPatchDesyncCount }
    })
    expect(res.ok).toBe(true)
    expect(res.order).toStrictEqual(['r3', 'r4', 'r1', 'r5'])
    expect(res.desync).toBe(0)
  } finally {
    await close()
  }
})

it('RegionPatch 保留浏览器自己的内容：ignore 节点里的、流式列表已有的项、还没送达的隐藏字段值', async () => {
  const region = (label: string, hidden: string, items: string) => `<section id="box" data-livecell-key="box"><p>${label}</p><div id="slot" data-livecell-ignore=""></div><ul id="feed" data-kxed-stream="feed">${items}</ul><input id="carrier" type="hidden" data-livecell-bind="field:color" value="${hidden}"></section>`
  const item = (key: string, text: string) => `<li data-kxed-stream-key="${key}">${text}</li>`
  const { page, failures, close } = await openPage(browser, `<main id="lc-p" data-livecell-page="p" data-livecell-push="none">${region('old', 'red', item('a', 'A') + item('b', 'B'))}</main>`)
  try {
    const state = await page.evaluate(
      (html) => {
        window.element('#slot').innerHTML = '<svg></svg>'
        const carrier = window.element<HTMLInputElement>('#carrier')
        carrier.value = 'blue'
        carrier.dispatchEvent(new Event('change', { bubbles: true }))
        const applied = window.kxedHooks.patchFrame('p', window.element('#lc-p'), { base_seq: 0, next_seq: 1, templates: [], ops: [{ RegionPatch: { target: 'key:box', html } }] })
        return { applied, label: window.element('#box p').textContent, slot: window.element('#slot').innerHTML, feed: Array.from(window.element('#feed').children, (child) => child.textContent), carrier: carrier.value }
      },
      region('new', 'red', item('b', 'B2') + item('c', 'C')),
    )
    expect(state).toStrictEqual({ applied: true, label: 'new', slot: '<svg></svg>', feed: ['A', 'B2', 'C'], carrier: 'blue' })
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('真实 Chromium 中遇到无法解码的未知 PatchOp 时显示可见的重载提示，未保存的输入不清空', async () => {
  const { page, close } = await openPage(
    browser,
    `<div id="lc-p1" data-livecell-page="p1" data-livecell-connection="c1" data-livecell-csrf="csrf1" data-livecell-revision="0" data-livecell-endpoint="/_livecell">
      <form><input id="draft-input" name="title" value="unsaved draft" /></form>
      <button id="act-btn" type="button" data-livecell-click="save">Save</button>
    </div>`,
  )
  try {
    const res = await page.evaluate(async () => {
      const seenHeaders: (string | null)[] = []
      const origFetch = window.fetch
      window.fetch = async (_input, init = {}) => {
        const headers = new Headers(init.headers ?? {})
        seenHeaders.push(headers.get('x-kxed-livecell-caps'))
        const body = typeof init.body === 'string' ? (JSON.parse(init.body) as { event_id?: string }) : {}
        return new Response(
          JSON.stringify({
            version: 1,
            page: 'p1',
            event_id: body.event_id,
            revision: 1,
            returns: [],
            dispatches: [],
            assets: [],
            effects: [
              {
                kind: 'patch',
                target: 'p1',
                frame: {
                  base_seq: 0,
                  next_seq: 1,
                  templates: [],
                  ops: [{ FutureUnknownOpV99: { target: 'x' } }],
                },
              },
            ],
          }),
          { status: 200, headers: { 'content-type': 'application/json' } },
        )
      }
      try {
        const btn = window.element('#act-btn')
        btn.click()
        await new Promise((r) => setTimeout(r, 120))
        const notice = document.getElementById('lc-livecell-version-mismatch')
        const inputVal = window.element<HTMLInputElement>('#draft-input').value
        const busy = btn.getAttribute('aria-busy') === 'true'
        return {
          seenHeaders,
          noticeVisible: Boolean(notice && notice.textContent.trim().length > 0),
          hasReloadBtn: Boolean(notice?.querySelector('button.kxed-color-primary')),
          inputVal,
          busy,
        }
      } finally {
        window.fetch = origFetch
      }
    })
    expect(res.seenHeaders.includes('region-patch'), `HTTP 请求要带 x-kxed-livecell-caps: region-patch，实际 ${JSON.stringify(res.seenHeaders)}`).toBeTruthy()
    expect(res.noticeVisible, '未知 PatchOp 要显示版本不匹配提示').toBe(true)
    expect(res.hasReloadBtn, '版本不匹配提示要提供重新加载按钮').toBe(true)
    expect(res.inputVal, '未保存的输入不能清空').toBe('unsaved draft')
    expect(res.busy, '按钮的忙碌状态要清除').toBe(false)
  } finally {
    await close()
  }
})
