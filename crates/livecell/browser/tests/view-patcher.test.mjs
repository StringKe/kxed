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

test('real Chromium decodes Rust-serialized Effect::Patch responses, auto-hydrates manifest, and applies SetText + FullSync frames end-to-end', async () => {
  const body = `
    <div data-livecell-page="pg" data-livecell-connection="conn-1" data-livecell-csrf="csrf-1" data-livecell-revision="0" data-livecell-endpoint="/_livecell" data-livecell-push="none">
      <div id="lc-pg" data-livecell-id="pg">
        <article>
          <h1 id="note-title"><!--kx:t-->Initial<!--/kx:t--></h1>
          <p id="note-status"><!--kx:t-->draft<!--/kx:t--></p>
        </article>
      </div>
      <script type="application/json" data-kx-hydrate>{"version":1,"seq":0,"root_template":0,"slot_count":2}</script>
    </div>`

  let step = 0
  const opened = await openPage(browser, body, {
    files: {
      '/_livecell': {
        type: 'application/json',
        body: '{}',
      },
    },
  })
  try {
    const { page } = opened
    await page.unroute('http://kxed.test/**')
    await page.route('http://kxed.test/_livecell', async (route) => {
      const req = route.request()
      if (req.method() === 'GET') {
        return route.fulfill({
          contentType: 'application/json',
          body: JSON.stringify({ limits: { operations: 64, request_bytes: 49152 } }),
        })
      }
      const incoming = JSON.parse(req.postData() || '{}')
      step += 1
      let effects
      if (step === 1) {
        // Exact Rust serde_json::to_string output for Effect::Patch (check.rs counterexample)
        effects = [
          {
            kind: 'patch',
            target: 'pg',
            frame: {
              base_seq: 0,
              next_seq: 1,
              ops: [{ SetText: { slot: 0, text: 'Updated Title & <Safe>' } }],
            },
          },
        ]
      } else if (step === 2) {
        // FullSync frame with full lc-pg wrapper falls back seamlessly to patchDomTree
        effects = [
          {
            kind: 'patch',
            target: 'pg',
            frame: {
              base_seq: 1,
              next_seq: 2,
              ops: [
                {
                  FullSync: {
                    html: '<div id="lc-pg" data-livecell-id="pg"><article><h1 id="note-title"><!--kx:t-->Synced Title<!--/kx:t--></h1><p id="note-status"><!--kx:t-->published<!--/kx:t--></p></article></div>',
                  },
                },
              ],
            },
          },
        ]
      } else {
        // Follow-up incremental SetText after FullSync verifies seq & re-hydration
        effects = [
          {
            kind: 'patch',
            target: 'pg',
            frame: {
              base_seq: 2,
              next_seq: 3,
              ops: [{ SetText: { slot: 1, text: 'archived' } }],
            },
          },
        ]
      }
      return route.fulfill({
        contentType: 'application/json',
        body: JSON.stringify({
          version: 1,
          page: 'pg',
          event_id: incoming.event_id,
          revision: step,
          assets: [],
          effects,
        }),
      })
    })

    await page.evaluate(() => window.$kxed.send('rename', { value: 'Updated Title & <Safe>' }))
    await nextFrame(page)
    const afterPatch1 = await page.evaluate(() => ({
      title: document.getElementById('note-title').textContent,
      status: document.getElementById('note-status').textContent,
    }))
    assert.deepEqual(afterPatch1, { title: 'Updated Title & <Safe>', status: 'draft' })

    await page.evaluate(() => window.$kxed.send('sync'))
    await nextFrame(page)
    const afterFullSync = await page.evaluate(() => ({
      title: document.getElementById('note-title').textContent,
      status: document.getElementById('note-status').textContent,
      nestedWrappers: document.querySelectorAll('#lc-pg').length,
    }))
    assert.deepEqual(afterFullSync, { title: 'Synced Title', status: 'published', nestedWrappers: 1 })

    await page.evaluate(() => window.$kxed.send('archive'))
    await nextFrame(page)
    const afterPatch3 = await page.evaluate(() => ({
      title: document.getElementById('note-title').textContent,
      status: document.getElementById('note-status').textContent,
    }))
    assert.deepEqual(afterPatch3, { title: 'Synced Title', status: 'archived' })

    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
