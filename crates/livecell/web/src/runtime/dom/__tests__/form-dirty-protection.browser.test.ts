import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { clearDirtyFields, confirmDirtyFields, confirmDirtyPaths, isControlUnconfirmed, markControlDirty, snapshotDirtyFields } from '../form-dirty'
import { fake } from '#tests/fake'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

it('#1 form-dirty 按表单作用域记录递增版本，只确认到快照版本为止', () => {
  const formA: HTMLFormElement = fake<HTMLFormElement>({ tagName: 'FORM', closest: () => formA })
  const formB: HTMLFormElement = fake<HTMLFormElement>({ tagName: 'FORM', closest: () => formB })
  const makeControl = (form: HTMLFormElement, path: string) =>
    fake<HTMLTextAreaElement>({
      nodeType: 1,
      tagName: 'TEXTAREA',
      closest: (sel: string) => (sel === 'form' ? form : null),
      getAttribute: (name: string) => (name === 'data-livecell-bind' ? path : null),
      dataset: { livecellBind: path },
    })
  const bodyA = makeControl(formA, 'field:body')
  const bodyB = makeControl(formB, 'field:body')
  clearDirtyFields()

  const v1 = markControlDirty(bodyA)
  expect(isControlUnconfirmed(bodyA)).toBe(true)
  expect(isControlUnconfirmed(bodyB)).toBe(false)

  const snap1 = snapshotDirtyFields(formA, ['field:body'])
  expect(snap1.length).toBe(1)
  expect(snap1[0]?.version).toBe(v1)

  const v2 = markControlDirty(bodyA)
  expect(v2 > v1).toBeTruthy()
  confirmDirtyFields(snap1)
  expect(isControlUnconfirmed(bodyA), '在途中的更新输入必须继续受保护').toBe(true)

  confirmDirtyPaths(formA, ['field:body'], v2)
  expect(isControlUnconfirmed(bodyA)).toBe(false)
  clearDirtyFields()
})

it('#1 真实 Chromium 中，失焦且未确认的表单输入在 Morph、Patch、FullSync 后保留，reset 与换记录时清掉', async () => {
  const body = `
    <div id="host">
      <form id="note-form" action="/notes/create" data-livecell-record="new">
        <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="">
        <textarea id="body" data-kx-s="1" data-livecell-bind="field:body"></textarea>
        <select id="cat" data-kx-s="2" data-livecell-bind="field:cat">
          <option value="a" selected>A</option>
          <option value="b">B</option>
        </select>
        <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
      </form>
      <form id="other-form" action="/notes/other">
        <textarea id="other-body" data-livecell-bind="field:body">other-init</textarea>
      </form>
    </div>`

  const opened = await openPage(browser, body)
  try {
    const result = await opened.page.evaluate(() => {
      const host = window.element('#host')
      const title = window.element('#title')
      const area = window.element<HTMLTextAreaElement>('#body')
      const cat = window.element<HTMLSelectElement>('#cat')
      const pin = window.element<HTMLInputElement>('#pin')
      const otherArea = window.element<HTMLTextAreaElement>('#other-body')
      const patcher = window.defined(window.Kxed?.viewPatcher)(host, { initialSeq: 0 })

      // 1. Type body first, blur to title, morph with stale server body -> body must stay
      area.focus()
      area.value = 'Preserve me'
      area.dispatchEvent(new Event('input', { bubbles: true }))
      cat.value = 'b'
      cat.dispatchEvent(new Event('change', { bubbles: true }))
      pin.checked = true
      pin.dispatchEvent(new Event('change', { bubbles: true }))
      title.focus()

      window.defined(window.Kxed?.patchDomTree)(
        host,
        `<div id="host">
          <form id="note-form" action="/notes/create" data-livecell-record="new">
            <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="Live Title">
            <textarea id="body" data-kx-s="1" data-livecell-bind="field:body">stale-server</textarea>
            <select id="cat" data-kx-s="2" data-livecell-bind="field:cat">
              <option value="a" selected>A</option>
              <option value="b">B</option>
            </select>
            <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
          </form>
          <form id="other-form" action="/notes/other">
            <textarea id="other-body" data-livecell-bind="field:body">other-updated</textarea>
          </form>
        </div>`,
      )
      const afterMorph = { body: area.value, cat: cat.value, pin: pin.checked, other: otherArea.value }

      // 2. Patch SetText / SetBoolProp must also respect blurred dirty controls
      patcher.hydrate()
      const edits = ['', '第一条', '<draft> & 😃', '第二条\n正文', 'Preserve me']
      const history: string[] = []
      for (const [step, value] of edits.entries()) {
        area.focus()
        area.value = value
        area.dispatchEvent(new Event('input', { bubbles: true }))
        title.focus()
        patcher.applyOp({ op: 'SetText', id: 1, text: `patch-stale-${step}` })
        history.push(area.value)
      }
      patcher.applyOp({ op: 'SetBoolProp', id: 3, prop: 'checked', value: false })
      const afterPatch = { body: area.value, pin: pin.checked }

      // 3. FullSync (non-sameWrapper innerHTML replacement) preserves dirty controls on same form identity
      patcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [
          {
            FullSync: {
              html: `<form id="note-form" action="/notes/create" data-livecell-record="new">
                <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="Synced">
                <textarea id="body" data-kx-s="1" data-livecell-bind="field:body">fullsync-stale</textarea>
                <select id="cat" data-kx-s="2" data-livecell-bind="field:cat"><option value="a" selected>A</option><option value="b">B</option></select>
                <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
              </form>`,
            },
          },
        ],
      })
      const afterFullSync = {
        body: window.element<HTMLTextAreaElement>('#body').value,
        cat: window.element<HTMLSelectElement>('#cat').value,
        pin: window.element<HTMLInputElement>('#pin').checked,
      }

      // 4. Explicit form.reset() clears dirty state so subsequent morph updates cleanly
      window.element<HTMLFormElement>('#note-form').reset()
      window.defined(window.Kxed?.patchDomTree)(
        host,
        `<div id="host"><form id="note-form" action="/notes/create" data-livecell-record="new">
          <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="ResetTitle">
          <textarea id="body" data-kx-s="1" data-livecell-bind="field:body">server-after-reset</textarea>
          <select id="cat" data-kx-s="2" data-livecell-bind="field:cat"><option value="a" selected>A</option><option value="b">B</option></select>
          <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
        </form></div>`,
      )
      const afterReset = window.element<HTMLTextAreaElement>('#body').value

      // 5. Switching record (data-livecell-record changes) clears dirty state and loads new record
      const bodyEl = window.element<HTMLTextAreaElement>('#body')
      bodyEl.value = 'dirty-record-1'
      bodyEl.dispatchEvent(new Event('input', { bubbles: true }))
      window.defined(window.Kxed?.patchDomTree)(
        host,
        `<div id="host"><form id="note-form" action="/notes/42/edit" data-livecell-record="42">
          <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="Record 42">
          <textarea id="body" data-kx-s="1" data-livecell-bind="field:body">Record 42 Body</textarea>
          <select id="cat" data-kx-s="2" data-livecell-bind="field:cat"><option value="a" selected>A</option><option value="b">B</option></select>
          <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
        </form></div>`,
      )
      const afterSwitch = window.element<HTMLTextAreaElement>('#body').value
      patcher.destroy()
      return { history, afterMorph, afterPatch, afterFullSync, afterReset, afterSwitch }
    })

    await nextFrame(opened.page)
    expect(result.history).toStrictEqual(['', '第一条', '<draft> & 😃', '第二条\n正文', 'Preserve me'])
    expect(result.afterMorph).toStrictEqual({ body: 'Preserve me', cat: 'b', pin: true, other: 'other-updated' })
    expect(result.afterPatch).toStrictEqual({ body: 'Preserve me', pin: true })
    expect(result.afterFullSync).toStrictEqual({ body: 'Preserve me', cat: 'b', pin: true })
    expect(result.afterReset).toBe('server-after-reset')
    expect(result.afterSwitch).toBe('Record 42 Body')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('#1.2a ReplaceBlock 与按 key 的 Replace 保留未确认草稿，不串到别的记录或行', async () => {
  const opened = await openPage(browser, '<div id="stage"></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const stage = window.element('#stage')

      // 1. auto-form-block: ReplaceBlock inside form preserves blurred draft & dirty state
      const blockHost = document.createElement('div')
      blockHost.innerHTML = '<form id="f"><!--kx:b:0--><textarea data-livecell-bind="field:body">old</textarea><span><!--kx:t-->first<!--/kx:t--></span><!--/kx:b:0--></form>'
      stage.appendChild(blockHost)
      const blockPatcher = window.defined(window.Kxed?.viewPatcher)(blockHost, { initialSeq: 0 })
      const blockArea = window.element<HTMLTextAreaElement>('textarea', blockHost)
      blockArea.focus()
      blockArea.value = 'draft'
      blockArea.dispatchEvent(new Event('input', { bubbles: true }))
      blockArea.blur()
      const blockRes = blockPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ ReplaceBlock: { slot: 0, html: '<textarea data-livecell-bind="field:body">old</textarea><span><!--kx:t-->next<!--/kx:t--></span>' } }],
      })
      const afterBlockReplace = {
        ok: blockRes.ok,
        value: window.element<HTMLTextAreaElement>('textarea', blockHost).value,
        hint: window.element('span', blockHost).textContent,
      }
      // Subsequent SetText on the replaced textarea must still respect restored dirty state
      blockPatcher.applyFrame({
        base_seq: 1,
        next_seq: 2,
        templates: [],
        ops: [{ ReplaceBlock: { slot: 0, html: '<textarea data-kx-s="0" data-livecell-bind="field:body">old2</textarea><span>next2</span>' } }],
      })
      blockPatcher.applyOp({ op: 'SetText', id: 0, text: 'stale-after-replace' })
      const afterSubsequentSetText = window.element<HTMLTextAreaElement>('textarea', blockHost).value
      blockPatcher.destroy()

      // 2. ReplaceBlock switching data-livecell-record must NOT leak draft to the new record
      const switchHost = document.createElement('div')
      switchHost.innerHTML = '<form id="rec-form"><!--kx:b:0--><div data-livecell-record="1"><textarea data-livecell-bind="field:body">r1</textarea></div><!--/kx:b:0--></form>'
      stage.appendChild(switchHost)
      const switchPatcher = window.defined(window.Kxed?.viewPatcher)(switchHost, { initialSeq: 0 })
      const swArea = window.element<HTMLTextAreaElement>('textarea', switchHost)
      swArea.value = 'r1-draft'
      swArea.dispatchEvent(new Event('input', { bubbles: true }))
      switchPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ ReplaceBlock: { slot: 0, html: '<div data-livecell-record="2"><textarea data-livecell-bind="field:body">r2-server</textarea></div>' } }],
      })
      const afterRecordSwitch = window.element<HTMLTextAreaElement>('textarea', switchHost).value
      switchPatcher.destroy()

      // 3. Keyed list Replace preserves edited row draft without touching sibling row
      const rowHost = document.createElement('div')
      rowHost.innerHTML = '<form id="list-form"><ul><!--kx:b:0--><!--kx:k:1--><li><textarea data-livecell-bind="field:body">row1</textarea><span>v1</span></li><!--/kx:k:1--><!--kx:k:2--><li><textarea data-livecell-bind="field:body">row2</textarea><span>v1</span></li><!--/kx:k:2--><!--/kx:b:0--></ul></form>'
      stage.appendChild(rowHost)
      const rowPatcher = window.defined(window.Kxed?.viewPatcher)(rowHost, { initialSeq: 0 })
      const row1Area = window.element<HTMLTextAreaElement>('textarea', rowHost)
      row1Area.focus()
      row1Area.value = 'row1-draft'
      row1Area.dispatchEvent(new Event('input', { bubbles: true }))
      row1Area.blur()
      const rowRes = rowPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [
          {
            KeyedList: {
              slot: 0,
              ops: [{ Replace: { key: { UInt: 1 }, html: '<li><textarea data-livecell-bind="field:body">row1-server</textarea><span>v2</span></li>' } }, { Replace: { key: { UInt: 2 }, html: '<li><textarea data-livecell-bind="field:body">row2-server</textarea><span>v2</span></li>' } }],
            },
          },
        ],
      })
      const rowValues = Array.from(rowHost.querySelectorAll('textarea')).map((t) => t.value)
      const rowBadges = Array.from(rowHost.querySelectorAll('span')).map((s) => s.textContent)
      rowPatcher.destroy()

      return { afterBlockReplace, afterSubsequentSetText, afterRecordSwitch, rowRes, rowValues, rowBadges }
    })

    await nextFrame(opened.page)
    expect(result.afterBlockReplace).toStrictEqual({ ok: true, value: 'draft', hint: 'next' })
    expect(result.afterSubsequentSetText).toBe('draft')
    expect(result.afterRecordSwitch).toBe('r2-server')
    expect(result.rowRes.ok).toBe(true)
    expect(result.rowValues).toStrictEqual(['row1-draft', 'row2-server'])
    expect(result.rowBadges).toStrictEqual(['v2', 'v2'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('#1.2b FullSync 按 id、data-livecell-form、name、序号区分兄弟表单，目标有歧义时不回填', async () => {
  const opened = await openPage(browser, '<div id="stage"></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const stage = window.element('#stage')
      const runDouble = (html: string) => {
        const root = document.createElement('div')
        root.innerHTML = html
        stage.appendChild(root)
        const patcher = window.defined(window.Kxed?.viewPatcher)(root, { initialSeq: 0 })
        const first = window.element<HTMLTextAreaElement>('textarea', root)
        first.focus()
        first.value = 'draft'
        first.dispatchEvent(new Event('input', { bubbles: true }))
        first.blur()
        patcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: [{ FullSync: { html } }] })
        const fields = Array.from(root.querySelectorAll('textarea')).map((t) => t.value)
        patcher.destroy()
        root.remove()
        return fields
      }

      const byId = runDouble('<form id="A" action="/save"><textarea data-livecell-bind="field:body">A0</textarea></form>' + '<form id="B" action="/save"><textarea data-livecell-bind="field:body">B0</textarea></form>')
      const byFormAttr = runDouble('<form data-livecell-form="fa" action="/save"><textarea data-livecell-bind="field:body">A0</textarea></form>' + '<form data-livecell-form="fb" action="/save"><textarea data-livecell-bind="field:body">B0</textarea></form>')
      const byName = runDouble('<form name="na" action="/save"><textarea data-livecell-bind="field:body">A0</textarea></form>' + '<form name="nb" action="/save"><textarea data-livecell-bind="field:body">B0</textarea></form>')
      const byOrdinal = runDouble('<form action="/save"><textarea data-livecell-bind="field:body">A0</textarea></form>' + '<form action="/save"><textarea data-livecell-bind="field:body">B0</textarea></form>')
      const ambiguousDupId = runDouble('<form id="dup" action="/save"><textarea data-livecell-bind="field:body">A0</textarea></form>' + '<form id="dup" action="/save"><textarea data-livecell-bind="field:body">B0</textarea></form>')
      const ambiguousSameForm = runDouble('<form id="same" action="/save"><textarea data-livecell-bind="field:body">A0</textarea><textarea data-livecell-bind="field:body">B0</textarea></form>')

      return { byId, byFormAttr, byName, byOrdinal, ambiguousDupId, ambiguousSameForm }
    })

    await nextFrame(opened.page)
    expect(result.byId).toStrictEqual(['draft', 'B0'])
    expect(result.byFormAttr).toStrictEqual(['draft', 'B0'])
    expect(result.byName).toStrictEqual(['draft', 'B0'])
    expect(result.byOrdinal).toStrictEqual(['draft', 'B0'])
    expect(result.ambiguousDupId).toStrictEqual(['A0', 'B0'])
    expect(result.ambiguousSameForm).toStrictEqual(['A0', 'B0'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('同组单选项有独立键时，更新其他字段不会选回原值', async () => {
  const body = `<div id="host"><form id="customer">
    <div data-livecell-field="level">
      <label data-livecell-key="option:level:normal"><input type="radio" name="level" data-livecell-bind="field:level" value="normal" checked></label>
      <label data-livecell-key="option:level:silver"><input type="radio" name="level" data-livecell-bind="field:level" value="silver"></label>
    </div>
    <button type="button">地区</button>
  </form></div>`
  const opened = await openPage(browser, body)
  try {
    const result = await opened.page.evaluate((html) => {
      const host = window.element('#host')
      window.defined(window.Kxed?.viewPatcher)(host, { initialSeq: 0 })
      window.element('[value="silver"]', host).click()
      window.element('button', host).focus()
      window.defined(window.Kxed?.patchDomTree)(host, html.replace('地区', '广东'))
      const selected = host.querySelector<HTMLInputElement>('input:checked')?.value
      window.element<HTMLFormElement>('form', host).reset()
      return [selected, window.element('button', host).textContent, host.querySelector<HTMLInputElement>('input:checked')?.value]
    }, body)
    expect(result).toStrictEqual(['silver', '广东', 'normal'])
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
