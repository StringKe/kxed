import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { isSafeAttrName, isSafeUrl, checkTemplateId } from '../patch-guards'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'
import { EMPTY_FULL_SYNC_CASES, evalReportBoundaries, expectReportBoundaries, REPORT_EDGE_CASES } from './view-patcher-cases'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

it('XSS 防护拒绝不安全的属性名与危险 URL', () => {
  expect(isSafeAttrName('class')).toBe(true)
  expect(isSafeAttrName('data-kx-key')).toBe(true)
  expect(isSafeAttrName('aria-expanded')).toBe(true)
  expect(isSafeAttrName('onclick')).toBe(false)
  expect(isSafeAttrName('ONERROR')).toBe(false)
  expect(isSafeAttrName('srcdoc')).toBe(false)
  expect(isSafeAttrName('a"b')).toBe(false)

  expect(isSafeUrl('/admin/users')).toBe(true)
  expect(isSafeUrl('https://example.com/a?b=1')).toBe(true)
  expect(isSafeUrl('mailto:hi@example.com')).toBe(true)
  expect(isSafeUrl('data:image/png;base64,iVBORw0KGgo=')).toBe(true)
  expect(isSafeUrl('javascript:alert(1)')).toBe(false)
  expect(isSafeUrl('  \x00java\tscript:alert(1)')).toBe(false)
  expect(isSafeUrl('vbscript:msgbox(1)')).toBe(false)
  expect(isSafeUrl('data:text/html,<script>alert(1)</script>')).toBe(false)
  expect(isSafeUrl('data:image/svg+xml,<svg onload=alert(1)>')).toBe(false)

  expect(checkTemplateId(4294967295)).toBe(4294967295)
  expect(checkTemplateId('tpl_v1')).toBe('tpl_v1')
  expect(() => checkTemplateId(Number.MAX_SAFE_INTEGER + 2)).toThrow(RangeError)
  expect(() => checkTemplateId(-1)).toThrow(RangeError)
})

it('真实 Chromium 中不用 Alpine.morph，kxed-view-patcher 正确处理 C5 文本锚点 hydrate、空文本、区块、按 key 移动、XSS 与表单保护', async () => {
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
      const hasAlpineMorph = typeof Reflect.get(window.Alpine, 'morph') === 'function'
      const root = window.element('#view-root')
      const patcher = window.defined(window.Kxed?.viewPatcher)(root, { templateId: 4294967295 })

      // C5: slot 0 strictly binds to Text node, updates 0 -> 5
      const slot0Type = window.defined(patcher.refs.get(0)).nodeType
      patcher.applyOp({ op: 'SetText', id: 0, text: '5' })

      // Empty text slot "" -> "hello" -> ""
      const emptyType = window.defined(patcher.refs.get(1)).nodeType
      patcher.applyOp({ op: 'SetText', id: 1, text: 'hello' })
      const emptyMid = window.element('#empty').textContent
      patcher.applyOp({ op: 'SetText', id: 1, text: '' })
      const emptyEnd = window.element('#empty').textContent

      // Conditional block ReplaceBlock
      patcher.applyOp({ op: 'ReplaceBlock', block: 'cond', html: '<em><!--kx:t:10-->shown<!--/kx:t:10--></em>' })
      patcher.applyOp({ op: 'SetText', id: 10, text: 'updated' })
      const condText = window.element('#cond').textContent

      // XSS blocked on SetAttr
      const blockedOnclick = patcher.applyOp({ op: 'SetAttr', id: 'link', name: 'onclick', value: 'alert(1)' })
      const blockedJsHref = patcher.applyOp({ op: 'SetAttr', id: 'link', name: 'href', value: 'javascript:alert(1)' })
      const linkHref = window.element('#link').getAttribute('href')

      // Form focus/cursor protection + force reset
      const draft = window.element<HTMLInputElement>('#draft')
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
      const i1 = window.element('#i1')
      i1.focus()
      patcher.applyOp({ op: 'Move', block: 'rows', key: 'r1', beforeKey: 'r0' })
      const firstKey = window.element('tbody tr').getAttribute('data-kx-key')
      const sameNode = document.querySelector('tbody tr') === r1El
      const focusKept = document.activeElement === i1

      return {
        hasAlpineMorph,
        slot0Type,
        counterText: window.element('#counter').textContent,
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
    expect(result.hasAlpineMorph, 'Alpine.morph 必须彻底移除').toBe(false)
    expect(result.slot0Type).toBe(3)
    expect(result.counterText).toBe('5')
    expect(result.emptyType).toBe(3)
    expect(result.emptyMid).toBe('hello')
    expect(result.emptyEnd).toBe('')
    expect(result.condText).toBe('updated')
    expect(result.blockedOnclick).toBe(false)
    expect(result.blockedJsHref).toBe(false)
    expect(result.linkHref).toBe('/safe')
    expect(result.keptValue).toBe('typing')
    expect(result.keptCaret).toBe(3)
    expect(result.forcedValue).toBe('')
    expect(result.firstKey).toBe('r1')
    expect(result.sameNode).toBe(true)
    expect(result.focusKept).toBe(true)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('真实 Chromium 解码 Rust 序列化的 Effect::Patch 响应，按清单自动 hydrate，端到端应用 SetText 与 FullSync 帧', async () => {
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
      const incoming: { event_id?: string } = JSON.parse(req.postData() ?? '{}')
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
      title: window.element('#note-title').textContent,
      status: window.element('#note-status').textContent,
    }))
    expect(afterPatch1).toStrictEqual({ title: 'Updated Title & <Safe>', status: 'draft' })

    await page.evaluate(() => window.$kxed.send('sync'))
    await nextFrame(page)
    const afterFullSync = await page.evaluate(() => ({
      title: window.element('#note-title').textContent,
      status: window.element('#note-status').textContent,
      nestedWrappers: document.querySelectorAll('#lc-pg').length,
    }))
    expect(afterFullSync).toStrictEqual({ title: 'Synced Title', status: 'published', nestedWrappers: 1 })

    await page.evaluate(() => window.$kxed.send('archive'))
    await nextFrame(page)
    const afterPatch3 = await page.evaluate(() => ({
      title: window.element('#note-title').textContent,
      status: window.element('#note-status').textContent,
    }))
    expect(afterPatch3).toStrictEqual({ title: 'Synced Title', status: 'archived' })

    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('真实 Chromium 中 4 个静默打错补丁的反例、动态属性槽、InsertBefore 后的更新、大数 key 与半帧失败后的 FullSync 恢复都结果正确', async () => {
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
      const stripComments = (el: Element) => el.innerHTML.replace(/<!--[\s\S]*?-->/g, '')

      // 1. list-second-text + list-append + follow-up Patch/Move/Replace/Remove + large key
      const listRoot = window.element('#case-list')
      const listPatcher = window.defined(window.Kxed?.viewPatcher)(listRoot)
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
      const tableRoot = window.element('#case-table')
      const tablePatcher = window.defined(window.Kxed?.viewPatcher)(tableRoot)
      const tableRes = tablePatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: 2 }, ops: [{ SetText: { slot: 2, text: 'changed' } }] } }] } }],
      })
      const tableAfter = stripComments(tableRoot)

      // 3. nested-text (PatchChild scopes to block 1; block 1 advances parent autoSlot to 2)
      const nestedRoot = window.element('#case-nested')
      const nestedPatcher = window.defined(window.Kxed?.viewPatcher)(nestedRoot)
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
      const escapedRoot = window.element('#case-escaped')
      const escapedPatcher = window.defined(window.Kxed?.viewPatcher)(escapedRoot)
      const escapedRes = escapedPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'C & D <E>' } }],
      })
      const escapedAfter = stripComments(escapedRoot)
      const escapedText = escapedRoot.textContent

      // 5. dynamic attr + after-attr text (multi-slot data-kx-s="0,1")
      const attrRoot = window.element('#case-attr')
      const attrPatcher = window.defined(window.Kxed?.viewPatcher)(attrRoot)
      const attrRes1 = attrPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetAttr: { slot: 0, name: 'title', value: 'new', force: false } }, { RemoveAttr: { slot: 1, name: 'data-state' } }, { SetText: { slot: 2, text: 'second' } }],
      })
      const attrAfter = stripComments(attrRoot)

      // 6. half-frame failure must not advance seq, blocks subsequent incremental frames, and recovers via FullSync
      const halfRoot = window.element('#case-half-frame')
      const halfPatcher = window.defined(window.Kxed?.viewPatcher)(halfRoot)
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

    expect(result.listRes1).toStrictEqual({ ok: true, seq: 1 })
    expect(result.listAfter1).toBe('<ul><li>AAA</li><li>changed</li><li>CCC</li></ul>')
    expect(result.listRes2).toStrictEqual({ ok: true, seq: 2 })
    expect(result.listRes3).toStrictEqual({ ok: true, seq: 3 })
    expect(result.listAfter3).toBe('<ul><li>big-v2</li><li>AAA</li><li>changed</li><li>CCC</li><li>DDD-v2</li></ul>')
    expect(result.dupInsertRes).toStrictEqual({ ok: false, reason: 'op_failed' })

    expect(result.tableRes).toStrictEqual({ ok: true, seq: 1 })
    expect(result.tableAfter).toBe('<table><tbody><tr data-kx-s="0" data-id="1"><td>1</td><td>AAA</td><td>next</td></tr><tr data-kx-s="0" data-id="2"><td>2</td><td>changed</td><td>next</td></tr><tr data-kx-s="0" data-id="3"><td>3</td><td>CCC</td><td>next</td></tr></tbody></table>')

    expect(result.nestedRes1).toStrictEqual({ ok: true, seq: 1 })
    expect(result.nestedAfter1).toBe('<div><b>parent</b><span>changed</span><p>tail</p></div>')
    expect(result.nestedRes2).toStrictEqual({ ok: true, seq: 2 })
    expect(result.nestedAfter2).toBe('<div><b>parent</b><span>changed</span><p>tail-2</p></div>')
    expect(result.nestedMissingRes).toStrictEqual({ ok: false, reason: 'op_failed' })
    expect(result.nestedSeqAfterMissing).toBe(2)

    expect(result.escapedRes).toStrictEqual({ ok: true, seq: 1 })
    expect(result.escapedText).toBe('C & D <E>')
    expect(result.escapedAfter).toBe('<p>C &amp; D &lt;E&gt;</p>')

    expect(result.attrRes1).toStrictEqual({ ok: true, seq: 1 })
    expect(result.attrAfter).toBe('<p data-kx-s="0,1" title="new">second</p>')

    expect(result.halfFail).toStrictEqual({ ok: false, reason: 'op_failed' })
    expect(result.seqAfterHalfFail).toBe(0)
    expect(result.blockedAfterDesync).toStrictEqual({ ok: false, reason: 'desynced' })
    expect(result.recovered).toStrictEqual({ ok: true, seq: 2 })
    expect(result.afterRecoveryPatch).toStrictEqual({ ok: true, seq: 3 })
    expect(result.halfFinal).toBe('<div><span>healthy</span></div>')

    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('真实 Chromium 通过全部 12 个报告边界用例、嵌套原子失步恢复与扩展边界不变量', async () => {
  const opened = await openPage(browser, '<div id="boundary-host"></div>')
  try {
    const res = await opened.page.evaluate(evalReportBoundaries, { edgeCases: REPORT_EDGE_CASES, fullSyncCases: EMPTY_FULL_SYNC_CASES })
    expectReportBoundaries(res)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
