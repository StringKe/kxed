import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { isSafeAttrName, isSafeUrl, checkTemplateId } from '../dom/view-patcher.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

test('XSS guards reject unsafe attribute names and dangerous URLs', () => {
  assert.equal(isSafeAttrName('class'), true)
  assert.equal(isSafeAttrName('data-kx-key'), true)
  assert.equal(isSafeAttrName('aria-expanded'), true)
  assert.equal(isSafeAttrName('onclick'), false)
  assert.equal(isSafeAttrName('ONERROR'), false)
  assert.equal(isSafeAttrName('srcdoc'), false)
  assert.equal(isSafeAttrName('a"b'), false)

  assert.equal(isSafeUrl('/admin/users'), true)
  assert.equal(isSafeUrl('https://example.com/a?b=1'), true)
  assert.equal(isSafeUrl('mailto:hi@example.com'), true)
  assert.equal(isSafeUrl('data:image/png;base64,iVBORw0KGgo='), true)
  assert.equal(isSafeUrl('javascript:alert(1)'), false)
  assert.equal(isSafeUrl('  \x00java\tscript:alert(1)'), false)
  assert.equal(isSafeUrl('vbscript:msgbox(1)'), false)
  assert.equal(isSafeUrl('data:text/html,<script>alert(1)</script>'), false)
  assert.equal(isSafeUrl('data:image/svg+xml,<svg onload=alert(1)>'), false)

  assert.equal(checkTemplateId(4294967295), 4294967295)
  assert.equal(checkTemplateId('tpl_v1'), 'tpl_v1')
  assert.throws(() => checkTemplateId(Number.MAX_SAFE_INTEGER + 2), RangeError)
  assert.throws(() => checkTemplateId(-1), RangeError)
})

test('kxed-view-patcher fixes C5 text anchor hydration, empty text, blocks, keyed Move, XSS & form protection in real Chromium without Alpine.morph', async () => {
  const body = `
    <div id="view-root">
      <span id="counter"><!--kx:t-->0<!--/kx:t--></span>
      <p id="empty"><!--kx:t:1--><!--/kx:t:1--></p>
      <div id="cond"><!--kx:b:cond--><!--/kx:b:cond--></div>
      <a id="link" data-kx-s="link" href="/safe">go</a>
      <input id="draft" data-kx-s="draft" type="text" value="init">
      <table><tbody><!--kx:b:rows--><tr data-kx-key="r0"><td><!--kx:t:c0-->a<!--/kx:t:c0--></td><td><input id="i0" value="x"></td></tr><tr data-kx-key="r1"><td><!--kx:t:c1-->b<!--/kx:t:c1--></td><td><input id="i1" value="y"></td></tr><!--/kx:b:rows--></tbody></table>
    </div>`

  const opened = await openPage(browser, body)
  try {
    const { page } = opened
    const result = await page.evaluate(() => {
      const hasAlpineMorph = typeof window.Alpine?.morph === 'function'
      const root = document.getElementById('view-root')
      const patcher = window.Kxed.viewPatcher(root, { templateId: 4294967295 })

      // C5: slot 0 strictly binds to Text node, updates 0 -> 5
      const slot0Type = patcher.refs.get(0).nodeType
      patcher.applyOp({ op: 'SetText', id: 0, text: '5' })

      // Empty text slot "" -> "hello" -> ""
      const emptyType = patcher.refs.get(1).nodeType
      patcher.applyOp({ op: 'SetText', id: 1, text: 'hello' })
      const emptyMid = document.getElementById('empty').textContent
      patcher.applyOp({ op: 'SetText', id: 1, text: '' })
      const emptyEnd = document.getElementById('empty').textContent

      // Conditional block ReplaceBlock
      patcher.applyOp({ op: 'ReplaceBlock', block: 'cond', html: '<em><!--kx:t:10-->shown<!--/kx:t:10--></em>' })
      patcher.applyOp({ op: 'SetText', id: 10, text: 'updated' })
      const condText = document.getElementById('cond').textContent

      // XSS blocked on SetAttr
      const blockedOnclick = patcher.applyOp({ op: 'SetAttr', id: 'link', name: 'onclick', value: 'alert(1)' })
      const blockedJsHref = patcher.applyOp({ op: 'SetAttr', id: 'link', name: 'href', value: 'javascript:alert(1)' })
      const linkHref = document.getElementById('link').getAttribute('href')

      // Form focus/cursor protection + force reset
      const draft = document.getElementById('draft')
      draft.focus()
      draft.value = 'typing'
      draft.setSelectionRange(3, 3)
      patcher.applyOp({ op: 'SetAttr', id: 'draft', name: 'value', value: 'server-stale' })
      const keptValue = draft.value
      const keptCaret = draft.selectionStart
      patcher.applyOp({ op: 'SetAttr', id: 'draft', name: 'value', value: '', force: true })
      const forcedValue = draft.value

      // Keyed Move preserves DOM node identity & focus
      const r1El = document.querySelector('tr[data-kx-key="r1"]')
      const i1 = document.getElementById('i1')
      i1.focus()
      patcher.applyOp({ op: 'Move', block: 'rows', key: 'r1', beforeKey: 'r0' })
      const firstKey = document.querySelector('tbody tr').getAttribute('data-kx-key')
      const sameNode = document.querySelector('tbody tr') === r1El
      const focusKept = document.activeElement === i1

      return {
        hasAlpineMorph,
        slot0Type,
        counterText: document.getElementById('counter').textContent,
        emptyType,
        emptyMid,
        emptyEnd,
        condText,
        blockedOnclick,
        blockedJsHref,
        linkHref,
        keptValue,
        keptCaret,
        forcedValue,
        firstKey,
        sameNode,
        focusKept,
      }
    })
    await nextFrame(page)
    assert.equal(result.hasAlpineMorph, false, 'Alpine.morph must be completely removed')
    assert.equal(result.slot0Type, 3)
    assert.equal(result.counterText, '5')
    assert.equal(result.emptyType, 3)
    assert.equal(result.emptyMid, 'hello')
    assert.equal(result.emptyEnd, '')
    assert.equal(result.condText, 'updated')
    assert.equal(result.blockedOnclick, false)
    assert.equal(result.blockedJsHref, false)
    assert.equal(result.linkHref, '/safe')
    assert.equal(result.keptValue, 'typing')
    assert.equal(result.keptCaret, 3)
    assert.equal(result.forcedValue, '')
    assert.equal(result.firstKey, 'r1')
    assert.equal(result.sameNode, true)
    assert.equal(result.focusKept, true)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
