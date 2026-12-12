import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { clearDirtyFields, confirmDirtyFields, confirmDirtyPaths, isControlUnconfirmed, markControlDirty, snapshotDirtyFields } from '../dom/form-dirty.ts'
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
      patcher.applyOp({ op: 'SetText', id: 1, text: 'patch-stale' })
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
      return { afterMorph, afterPatch, afterFullSync, afterReset, afterSwitch }
    })

    await nextFrame(opened.page)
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
