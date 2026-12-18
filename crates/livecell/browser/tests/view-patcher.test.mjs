import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { isSafeAttrName, isSafeUrl, checkTemplateId } from '../dom/view-patcher.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'
import { assertReportBoundaries, EMPTY_FULL_SYNC_CASES, evalReportBoundaries, REPORT_EDGE_CASES } from './support/view-patcher-cases.mjs'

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

test('real Chromium fixes all 4 silent-mispatch counterexamples, dynamic attr slots, follow-up updates after InsertBefore, large keys, and half-frame FullSync recovery', async () => {
  const body = `
    <div id="case-list"><ul><!--kx:b:0--><!--kx:k:1--><li><!--kx:t-->AAA<!--/kx:t--></li><!--/kx:k:1--><!--kx:k:2--><li><!--kx:t-->BBB<!--/kx:t--></li><!--/kx:k:2--><!--kx:k:3--><li><!--kx:t-->CCC<!--/kx:t--></li><!--/kx:k:3--><!--/kx:b:0--></ul></div>
    <div id="case-table"><table><tbody><!--kx:b:0--><!--kx:k:1--><tr data-kx-s="0" data-id="1"><td><!--kx:t-->1<!--/kx:t--></td><td><!--kx:t-->AAA<!--/kx:t--></td><td><!--kx:t-->next<!--/kx:t--></td></tr><!--/kx:k:1--><!--kx:k:2--><tr data-kx-s="0" data-id="2"><td><!--kx:t-->2<!--/kx:t--></td><td><!--kx:t-->BBB<!--/kx:t--></td><td><!--kx:t-->next<!--/kx:t--></td></tr><!--/kx:k:2--><!--kx:k:3--><tr data-kx-s="0" data-id="3"><td><!--kx:t-->3<!--/kx:t--></td><td><!--kx:t-->CCC<!--/kx:t--></td><td><!--kx:t-->next<!--/kx:t--></td></tr><!--/kx:k:3--><!--/kx:b:0--></tbody></table></div>
    <div id="case-nested"><div><b><!--kx:t-->parent<!--/kx:t--></b><!--kx:b:1--><span><!--kx:t-->child<!--/kx:t--></span><!--/kx:b:1--><p><!--kx:t-->tail<!--/kx:t--></p></div></div>
    <div id="case-escaped"><p><!--kx:t-->A<!--/kx:t--></p></div>
    <div id="case-attr"><p data-kx-s="0,1" title="abc" data-state="on"><!--kx:t-->first<!--/kx:t--></p></div>
    <div id="case-half-frame"><div><span><!--kx:t-->init<!--/kx:t--></span></div></div>`

  const opened = await openPage(browser, body)
  try {
    const { page } = opened
    const result = await page.evaluate(() => {
      const stripComments = (el) => el.innerHTML.replace(/<!--[\s\S]*?-->/g, '')

      // 1. list-second-text + list-append + follow-up Patch/Move/Replace/Remove + large key
      const listRoot = document.getElementById('case-list')
      const listPatcher = window.Kxed.viewPatcher(listRoot)
      const listRes1 = listPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: 2 }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }],
      })
      const listAfter1 = stripComments(listRoot)

      const listRes2 = listPatcher.applyFrame({
        base_seq: 1,
        next_seq: 2,
        templates: [],
        ops: [
          {
            KeyedList: {
              slot: 0,
              ops: [{ InsertBefore: { before_key: null, key: { UInt: 4 }, html: '<li><!--kx:t-->DDD<!--/kx:t--></li>' } }, { InsertBefore: { before_key: null, key: { Str: '9007199254740993' }, html: '<li><!--kx:t-->big<!--/kx:t--></li>' } }],
            },
          },
        ],
      })
      const listRes3 = listPatcher.applyFrame({
        base_seq: 2,
        next_seq: 3,
        templates: [],
        ops: [
          {
            KeyedList: {
              slot: 0,
              ops: [{ Patch: { key: { UInt: 4 }, ops: [{ SetText: { slot: 0, text: 'DDD-v2' } }] } }, { Patch: { key: { UInt: '9007199254740993' }, ops: [{ SetText: { slot: 0, text: 'big-v2' } }] } }, { MoveBefore: { before_key: { UInt: 1 }, key: { UInt: '9007199254740993' } } }],
            },
          },
        ],
      })
      const listAfter3 = stripComments(listRoot)
      const dupInsertRes = listPatcher.applyFrame({
        base_seq: 3,
        next_seq: 4,
        templates: [],
        ops: [{ KeyedList: { slot: 0, ops: [{ InsertBefore: { before_key: null, key: { UInt: 4 }, html: '<li>dup</li>' } }] } }],
      })

      // 2. table-second-text (dynamic attr slot 0 on <tr> + 3 text slots 1,2,3)
      const tableRoot = document.getElementById('case-table')
      const tablePatcher = window.Kxed.viewPatcher(tableRoot)
      const tableRes = tablePatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: 2 }, ops: [{ SetText: { slot: 2, text: 'changed' } }] } }] } }],
      })
      const tableAfter = stripComments(tableRoot)

      // 3. nested-text (PatchChild scopes to block 1; block 1 advances parent autoSlot to 2)
      const nestedRoot = document.getElementById('case-nested')
      const nestedPatcher = window.Kxed.viewPatcher(nestedRoot)
      const nestedRes1 = nestedPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ PatchChild: { slot: 1, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }],
      })
      const nestedAfter1 = stripComments(nestedRoot)
      const nestedRes2 = nestedPatcher.applyFrame({
        base_seq: 1,
        next_seq: 2,
        templates: [],
        ops: [{ SetText: { slot: 2, text: 'tail-2' } }],
      })
      const nestedAfter2 = stripComments(nestedRoot)
      const nestedMissingRes = nestedPatcher.applyFrame({
        base_seq: 2,
        next_seq: 3,
        templates: [],
        ops: [{ PatchChild: { slot: 99, ops: [{ SetText: { slot: 0, text: 'wrong' } }] } }],
      })

      // 4. escaped plain-text SetText (no double-escaping)
      const escapedRoot = document.getElementById('case-escaped')
      const escapedPatcher = window.Kxed.viewPatcher(escapedRoot)
      const escapedRes = escapedPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'C & D <E>' } }],
      })
      const escapedAfter = stripComments(escapedRoot)
      const escapedText = escapedRoot.textContent

      // 5. dynamic attr + after-attr text (multi-slot data-kx-s="0,1")
      const attrRoot = document.getElementById('case-attr')
      const attrPatcher = window.Kxed.viewPatcher(attrRoot)
      const attrRes1 = attrPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetAttr: { slot: 0, name: 'title', value: 'new', force: false } }, { RemoveAttr: { slot: 1, name: 'data-state' } }, { SetText: { slot: 2, text: 'second' } }],
      })
      const attrAfter = stripComments(attrRoot)

      // 6. half-frame failure must not advance seq, blocks subsequent incremental frames, and recovers via FullSync
      const halfRoot = document.getElementById('case-half-frame')
      const halfPatcher = window.Kxed.viewPatcher(halfRoot)
      const halfFail = halfPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'partial' } }, { SetText: { slot: 99, text: 'boom' } }],
      })
      const seqAfterHalfFail = halfPatcher.lastAppliedSeq
      const blockedAfterDesync = halfPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'should-block' } }],
      })
      const recovered = halfPatcher.applyFrame({
        base_seq: 0,
        next_seq: 2,
        templates: [],
        ops: [{ FullSync: { html: '<div><span><!--kx:t-->synced<!--/kx:t--></span></div>' } }],
      })
      const afterRecoveryPatch = halfPatcher.applyFrame({
        base_seq: 2,
        next_seq: 3,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'healthy' } }],
      })
      const halfFinal = stripComments(halfRoot)

      return {
        listRes1,
        listAfter1,
        listRes2,
        listRes3,
        listAfter3,
        dupInsertRes,
        tableRes,
        tableAfter,
        nestedRes1,
        nestedAfter1,
        nestedRes2,
        nestedAfter2,
        nestedMissingRes,
        nestedSeqAfterMissing: nestedPatcher.lastAppliedSeq,
        escapedRes,
        escapedAfter,
        escapedText,
        attrRes1,
        attrAfter,
        halfFail,
        seqAfterHalfFail,
        blockedAfterDesync,
        recovered,
        afterRecoveryPatch,
        halfFinal,
      }
    })
    await nextFrame(page)

    assert.deepEqual(result.listRes1, { ok: true, seq: 1 })
    assert.equal(result.listAfter1, '<ul><li>AAA</li><li>changed</li><li>CCC</li></ul>')
    assert.deepEqual(result.listRes2, { ok: true, seq: 2 })
    assert.deepEqual(result.listRes3, { ok: true, seq: 3 })
    assert.equal(result.listAfter3, '<ul><li>big-v2</li><li>AAA</li><li>changed</li><li>CCC</li><li>DDD-v2</li></ul>')
    assert.deepEqual(result.dupInsertRes, { ok: false, reason: 'op_failed' })

    assert.deepEqual(result.tableRes, { ok: true, seq: 1 })
    assert.equal(result.tableAfter, '<table><tbody><tr data-kx-s="0" data-id="1"><td>1</td><td>AAA</td><td>next</td></tr><tr data-kx-s="0" data-id="2"><td>2</td><td>changed</td><td>next</td></tr><tr data-kx-s="0" data-id="3"><td>3</td><td>CCC</td><td>next</td></tr></tbody></table>')

    assert.deepEqual(result.nestedRes1, { ok: true, seq: 1 })
    assert.equal(result.nestedAfter1, '<div><b>parent</b><span>changed</span><p>tail</p></div>')
    assert.deepEqual(result.nestedRes2, { ok: true, seq: 2 })
    assert.equal(result.nestedAfter2, '<div><b>parent</b><span>changed</span><p>tail-2</p></div>')
    assert.deepEqual(result.nestedMissingRes, { ok: false, reason: 'op_failed' })
    assert.equal(result.nestedSeqAfterMissing, 2)

    assert.deepEqual(result.escapedRes, { ok: true, seq: 1 })
    assert.equal(result.escapedText, 'C & D <E>')
    assert.equal(result.escapedAfter, '<p>C &amp; D &lt;E&gt;</p>')

    assert.deepEqual(result.attrRes1, { ok: true, seq: 1 })
    assert.equal(result.attrAfter, '<p data-kx-s="0,1" title="new">second</p>')

    assert.deepEqual(result.halfFail, { ok: false, reason: 'op_failed' })
    assert.equal(result.seqAfterHalfFail, 0)
    assert.deepEqual(result.blockedAfterDesync, { ok: false, reason: 'desynced' })
    assert.deepEqual(result.recovered, { ok: true, seq: 2 })
    assert.deepEqual(result.afterRecoveryPatch, { ok: true, seq: 3 })
    assert.equal(result.halfFinal, '<div><span>healthy</span></div>')

    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('real Chromium passes all 12 report edge cases, nested atomic desync recovery, and extended boundary invariants', async () => {
  const opened = await openPage(browser, '<div id="boundary-host"></div>')
  try {
    const edgeCases = []
    for (let depth = 1; depth <= 3; depth++) {
      for (let count = 1; count <= 6; count++) {
        const keys = Array.from({ length: count }, (_, i) => i + 1)
        const rows = keys.map((key) => `<!--kx:k:${key}--><li><!--kx:t-->${key}<!--/kx:t--></li><!--/kx:k:${key}-->`).join('')
        const before = `<ul>${'<!--kx:b:0-->'.repeat(depth + 1)}${rows}${'<!--/kx:b:0-->'.repeat(depth + 1)}</ul>`
        for (const target of keys) {
          let ops = [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: target }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }]
          for (let i = 0; i < depth; i++) ops = [{ PatchChild: { slot: 0, ops } }]
          const expected = `<ul>${keys.map((key) => `<li>${key === target ? 'changed' : key}</li>`).join('')}</ul>`
          edgeCases.push({ name: `nested-${depth}-${count}-${target}`, before, ops, expected })
        }
      }
    }
    const res = await opened.page.evaluate(evalReportBoundaries, { edgeCases: [...edgeCases, ...REPORT_EDGE_CASES], fullSyncCases: EMPTY_FULL_SYNC_CASES })
    assertReportBoundaries(assert, res)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
