import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { clearDirtyFields, confirmDirtyFields, confirmDirtyPaths, isControlUnconfirmed, markControlDirty, snapshotDirtyFields } from '../../src/dom/form-dirty.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

test('#1 form-dirty API tracks monotonic versions per form scope and confirms only up to snapshot version', () => {
  const formA = { tagName: 'FORM', closest: () => formA }
  const formB = { tagName: 'FORM', closest: () => formB }
  const makeControl = (form, path) => ({
    nodeType: 1,
    tagName: 'TEXTAREA',
    closest: (sel) => (sel === 'form' ? form : null),
    getAttribute: (name) => (name === 'data-livecell-bind' ? path : null),
    dataset: { livecellBind: path },
  })
  const bodyA = makeControl(formA, 'field:body')
  const bodyB = makeControl(formB, 'field:body')
  clearDirtyFields()

  const v1 = markControlDirty(bodyA)
  assert.equal(isControlUnconfirmed(bodyA), true)
  assert.equal(isControlUnconfirmed(bodyB), false)

  const snap1 = snapshotDirtyFields(formA, ['field:body'])
  assert.equal(snap1.length, 1)
  assert.equal(snap1[0].version, v1)

  const v2 = markControlDirty(bodyA)
  assert.ok(v2 > v1)
  confirmDirtyFields(snap1)
  assert.equal(isControlUnconfirmed(bodyA), true, 'newer in-flight input must stay protected')

  confirmDirtyPaths(formA, ['field:body'], v2)
  assert.equal(isControlUnconfirmed(bodyA), false)
  clearDirtyFields()
})

test('#1 real Chromium protects blurred unconfirmed form inputs across Morph, Patch, FullSync, reset, and record switch', async () => {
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
      const host = document.getElementById('host')
      const title = document.getElementById('title')
      const area = document.getElementById('body')
      const cat = document.getElementById('cat')
      const pin = document.getElementById('pin')
      const otherArea = document.getElementById('other-body')
      const patcher = window.Kxed.viewPatcher(host, { initialSeq: 0 })

      // 1. Type body first, blur to title, morph with stale server body -> body must stay
      area.focus()
      area.value = 'Preserve me'
      area.dispatchEvent(new Event('input', { bubbles: true }))
      cat.value = 'b'
      cat.dispatchEvent(new Event('change', { bubbles: true }))
      pin.checked = true
      pin.dispatchEvent(new Event('change', { bubbles: true }))
      title.focus()

      window.Kxed.patchDomTree(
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
      const history = []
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
        body: document.getElementById('body').value,
        cat: document.getElementById('cat').value,
        pin: document.getElementById('pin').checked,
      }

      // 4. Explicit form.reset() clears dirty state so subsequent morph updates cleanly
      document.getElementById('note-form').reset()
      window.Kxed.patchDomTree(
        host,
        `<div id="host"><form id="note-form" action="/notes/create" data-livecell-record="new">
          <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="ResetTitle">
          <textarea id="body" data-kx-s="1" data-livecell-bind="field:body">server-after-reset</textarea>
          <select id="cat" data-kx-s="2" data-livecell-bind="field:cat"><option value="a" selected>A</option><option value="b">B</option></select>
          <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
        </form></div>`,
      )
      const afterReset = document.getElementById('body').value

      // 5. Switching record (data-livecell-record changes) clears dirty state and loads new record
      const bodyEl = document.getElementById('body')
      bodyEl.value = 'dirty-record-1'
      bodyEl.dispatchEvent(new Event('input', { bubbles: true }))
      window.Kxed.patchDomTree(
        host,
        `<div id="host"><form id="note-form" action="/notes/42/edit" data-livecell-record="42">
          <input id="title" data-kx-s="0" data-livecell-model="field:title" type="text" value="Record 42">
          <textarea id="body" data-kx-s="1" data-livecell-bind="field:body">Record 42 Body</textarea>
          <select id="cat" data-kx-s="2" data-livecell-bind="field:cat"><option value="a" selected>A</option><option value="b">B</option></select>
          <input id="pin" data-kx-s="3" data-livecell-bind="field:pin" type="checkbox">
        </form></div>`,
      )
      const afterSwitch = document.getElementById('body').value
      patcher.destroy()
      return { history, afterMorph, afterPatch, afterFullSync, afterReset, afterSwitch }
    })

    await nextFrame(opened.page)
    assert.deepEqual(result.history, ['', '第一条', '<draft> & 😃', '第二条\n正文', 'Preserve me'])
    assert.deepEqual(result.afterMorph, { body: 'Preserve me', cat: 'b', pin: true, other: 'other-updated' })
    assert.deepEqual(result.afterPatch, { body: 'Preserve me', pin: true })
    assert.deepEqual(result.afterFullSync, { body: 'Preserve me', cat: 'b', pin: true })
    assert.equal(result.afterReset, 'server-after-reset')
    assert.equal(result.afterSwitch, 'Record 42 Body')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('#1.2a ReplaceBlock and keyed Replace preserve unconfirmed drafts without leaking across records or rows', async () => {
  const opened = await openPage(browser, '<div id="stage"></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const stage = document.getElementById('stage')

      // 1. auto-form-block: ReplaceBlock inside form preserves blurred draft & dirty state
      const blockHost = document.createElement('div')
      blockHost.innerHTML = '<form id="f"><!--kx:b:0--><textarea data-livecell-bind="field:body">old</textarea><span><!--kx:t-->first<!--/kx:t--></span><!--/kx:b:0--></form>'
      stage.appendChild(blockHost)
      const blockPatcher = window.Kxed.viewPatcher(blockHost, { initialSeq: 0 })
      const blockArea = blockHost.querySelector('textarea')
      blockArea.focus()
      blockArea.value = 'draft'
      blockArea.dispatchEvent(new Event('input', { bubbles: true }))
      blockArea.blur()
      const blockRes = blockPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        ops: [{ ReplaceBlock: { slot: 0, html: '<textarea data-livecell-bind="field:body">old</textarea><span><!--kx:t-->next<!--/kx:t--></span>' } }],
      })
      const afterBlockReplace = {
        ok: blockRes.ok,
        value: blockHost.querySelector('textarea').value,
        hint: blockHost.querySelector('span').textContent,
      }
      // Subsequent SetText on the replaced textarea must still respect restored dirty state
      blockPatcher.applyFrame({
        base_seq: 1,
        next_seq: 2,
        ops: [{ ReplaceBlock: { slot: 0, html: '<textarea data-kx-s="0" data-livecell-bind="field:body">old2</textarea><span>next2</span>' } }],
      })
      blockPatcher.applyOp({ op: 'SetText', id: 0, text: 'stale-after-replace' })
      const afterSubsequentSetText = blockHost.querySelector('textarea').value
      blockPatcher.destroy()

      // 2. ReplaceBlock switching data-livecell-record must NOT leak draft to the new record
      const switchHost = document.createElement('div')
      switchHost.innerHTML = '<form id="rec-form"><!--kx:b:0--><div data-livecell-record="1"><textarea data-livecell-bind="field:body">r1</textarea></div><!--/kx:b:0--></form>'
      stage.appendChild(switchHost)
      const switchPatcher = window.Kxed.viewPatcher(switchHost, { initialSeq: 0 })
      const swArea = switchHost.querySelector('textarea')
      swArea.value = 'r1-draft'
      swArea.dispatchEvent(new Event('input', { bubbles: true }))
      switchPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        ops: [{ ReplaceBlock: { slot: 0, html: '<div data-livecell-record="2"><textarea data-livecell-bind="field:body">r2-server</textarea></div>' } }],
      })
      const afterRecordSwitch = switchHost.querySelector('textarea').value
      switchPatcher.destroy()

      // 3. Keyed list Replace preserves edited row draft without touching sibling row
      const rowHost = document.createElement('div')
      rowHost.innerHTML = '<form id="list-form"><ul><!--kx:b:0--><!--kx:k:1--><li><textarea data-livecell-bind="field:body">row1</textarea><span>v1</span></li><!--/kx:k:1--><!--kx:k:2--><li><textarea data-livecell-bind="field:body">row2</textarea><span>v1</span></li><!--/kx:k:2--><!--/kx:b:0--></ul></form>'
      stage.appendChild(rowHost)
      const rowPatcher = window.Kxed.viewPatcher(rowHost, { initialSeq: 0 })
      const [row1Area] = rowHost.querySelectorAll('textarea')
      row1Area.focus()
      row1Area.value = 'row1-draft'
      row1Area.dispatchEvent(new Event('input', { bubbles: true }))
      row1Area.blur()
      const rowRes = rowPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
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
    assert.deepEqual(result.afterBlockReplace, { ok: true, value: 'draft', hint: 'next' })
    assert.equal(result.afterSubsequentSetText, 'draft')
    assert.equal(result.afterRecordSwitch, 'r2-server')
    assert.equal(result.rowRes.ok, true)
    assert.deepEqual(result.rowValues, ['row1-draft', 'row2-server'])
    assert.deepEqual(result.rowBadges, ['v2', 'v2'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('#1.2b FullSync isolates sibling forms by id, data-livecell-form, name, ordinal, and refuses ambiguous targets', async () => {
  const opened = await openPage(browser, '<div id="stage"></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const stage = document.getElementById('stage')
      const runDouble = (html) => {
        const root = document.createElement('div')
        root.innerHTML = html
        stage.appendChild(root)
        const patcher = window.Kxed.viewPatcher(root, { initialSeq: 0 })
        const first = root.querySelector('textarea')
        first.focus()
        first.value = 'draft'
        first.dispatchEvent(new Event('input', { bubbles: true }))
        first.blur()
        patcher.applyFrame({ base_seq: 0, next_seq: 1, ops: [{ FullSync: { html } }] })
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
    assert.deepEqual(result.byId, ['draft', 'B0'])
    assert.deepEqual(result.byFormAttr, ['draft', 'B0'])
    assert.deepEqual(result.byName, ['draft', 'B0'])
    assert.deepEqual(result.byOrdinal, ['draft', 'B0'])
    assert.deepEqual(result.ambiguousDupId, ['A0', 'B0'])
    assert.deepEqual(result.ambiguousSameForm, ['A0', 'B0'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('同组单选项有独立键时，更新其他字段不会选回原值', async () => {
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
      const host = document.getElementById('host')
      window.Kxed.viewPatcher(host, { initialSeq: 0 })
      host.querySelector('[value="silver"]').click()
      host.querySelector('button').focus()
      window.Kxed.patchDomTree(host, html.replace('地区', '广东'))
      const selected = host.querySelector('input:checked')?.value
      host.querySelector('form').reset()
      return [selected, host.querySelector('button').textContent, host.querySelector('input:checked')?.value]
    }, body)
    assert.deepEqual(result, ['silver', '广东', 'normal'])
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
