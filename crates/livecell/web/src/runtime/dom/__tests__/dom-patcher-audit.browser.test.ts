import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { decodeKeyComment, encodeKeyComment } from '../patch-guards'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

it('#5.1 控制字符、HTML 注释定界符与多字节 UTF-8 经 encodeKeyComment、decodeKeyComment 往返不变', () => {
  const keys = ['plain', 'a\nb', 'a\rb', 'a\r\nb', 'a\0b', 'a\uFFFDb', '100%--><', '中文🚀%2D\x1f\x7f']
  const encoded = new Set()
  for (const key of keys) {
    const enc = encodeKeyComment(key)
    expect(enc.includes('--')).toBe(false)
    expect(enc.includes('<')).toBe(false)
    expect(enc.includes('>')).toBe(false)
    expect(decodeKeyComment(enc)).toBe(key)
    encoded.add(enc)
  }
  expect(encoded.size).toBe(keys.length)
})

it('真实 Chromium 中 #5.1/#5.3/#5.6/#5.7/#5.8/#6 的不变量与 key 访问次数 O(1) 成立', async () => {
  const opened = await openPage(browser, '<div id="stage"></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const stage = window.element('#stage')

      // #5.1: duplicate keys desync and block patching; CR/LF/NUL/U+FFFD stay distinct
      const dupHost = document.createElement('div')
      dupHost.innerHTML = '<ul><!--kx:b:0--><!--kx:k:same--><li><!--kx:t-->1<!--/kx:t--></li><!--/kx:k:same--><!--kx:k:same--><li><!--kx:t-->2<!--/kx:t--></li><!--/kx:k:same--><!--/kx:b:0--></ul>'
      stage.appendChild(dupHost)
      const dupPatcher = window.defined(window.Kxed?.viewPatcher)(dupHost, { initialSeq: 0 })
      const dupDesynced = dupPatcher.isDesynced
      const dupRes = dupPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { Str: 'same' }, ops: [{ SetText: { slot: 0, text: 'bad' } }] } }] } }],
      })
      dupPatcher.destroy()

      const crlfHost = document.createElement('div')
      crlfHost.innerHTML =
        '<ul><!--kx:b:0--><!--kx:k:a%0Ab--><li><!--kx:t-->lf<!--/kx:t--></li><!--/kx:k:a%0Ab--><!--kx:k:a%0Db--><li><!--kx:t-->cr<!--/kx:t--></li><!--/kx:k:a%0Db--><!--kx:k:a%00b--><li><!--kx:t-->nul<!--/kx:t--></li><!--/kx:k:a%00b--><!--kx:k:a\uFFFDb--><li><!--kx:t-->rep<!--/kx:t--></li><!--/kx:k:a\uFFFDb--><!--/kx:b:0--></ul>'
      stage.appendChild(crlfHost)
      const crlfPatcher = window.defined(window.Kxed?.viewPatcher)(crlfHost, { initialSeq: 0 })
      const crlfRes = crlfPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [
          {
            KeyedList: {
              slot: 0,
              ops: [{ Patch: { key: { Str: 'a\nb' }, ops: [{ SetText: { slot: 0, text: 'LF-1' } }] } }, { Patch: { key: { Str: 'a\0b' }, ops: [{ SetText: { slot: 0, text: 'NUL-1' } }] } }],
            },
          },
        ],
      })
      const crlfTexts = Array.from(crlfHost.querySelectorAll('li')).map((el) => el.textContent)
      crlfPatcher.destroy()

      // #5.3: mixed text slot A<em>X</em>B preserved identically on mount and FullSync
      const mixedHost = document.createElement('div')
      mixedHost.innerHTML = '<p><!--kx:t-->before<em>middle</em>after<!--/kx:t--></p>'
      stage.appendChild(mixedHost)
      const mixedBefore = mixedHost.innerHTML
      const emBefore = mixedHost.querySelector('em')
      const mixedPatcher = window.defined(window.Kxed?.viewPatcher)(mixedHost, { initialSeq: 0 })
      const mixedAfterMount = mixedHost.innerHTML
      const emSame = mixedHost.querySelector('em') === emBefore
      mixedPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ FullSync: { html: '<p><!--kx:t-->C<em>Y</em>D<!--/kx:t--></p>' } }],
      })
      const mixedAfterFullSync = mixedHost.innerHTML
      mixedPatcher.applyFrame({
        base_seq: 1,
        next_seq: 2,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'plain-now' } }],
      })
      const mixedAfterSetText = mixedHost.textContent
      mixedPatcher.destroy()

      // #5.6: template.content recursive morph
      const tplHost = document.createElement('div')
      tplHost.innerHTML = '<template id="t1"><span title="old">v1</span></template>'
      stage.appendChild(tplHost)
      window.defined(window.Kxed?.patchDomTree)(tplHost, '<div><template id="t1"><span title="new">v2</span></template></div>')
      // lib.dom 的 cloneNode 返回 Node，模板内容的克隆实际是 DocumentFragment。
      const tplClone1 = window.defined((window.element<HTMLTemplateElement>('#t1').content.cloneNode(true) as DocumentFragment).firstElementChild)
      const tpl1 = { title: tplClone1.getAttribute('title'), text: tplClone1.textContent }
      window.defined(window.Kxed?.patchDomTree)(tplHost, '<div><template id="t1"><span title="v3">v3</span></template></div>')
      const tplClone2 = window.defined((window.element<HTMLTemplateElement>('#t1').content.cloneNode(true) as DocumentFragment).firstElementChild)
      const tpl2 = { title: tplClone2.getAttribute('title'), text: tplClone2.textContent }

      // #5.7: SVG namespace, foreignObject HTML namespace, and table row insertion
      const svgHost = document.createElement('div')
      svgHost.innerHTML = '<svg><!--kx:b:0--><!--/kx:b:0--><foreignObject><!--kx:b:1--><!--/kx:b:1--></foreignObject></svg><table><tbody><!--kx:b:2--><!--/kx:b:2--></tbody></table>'
      stage.appendChild(svgHost)
      const svgPatcher = window.defined(window.Kxed?.viewPatcher)(svgHost, { initialSeq: 0 })
      svgPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ ReplaceBlock: { slot: 0, html: '<circle cx="5" cy="5" r="4"></circle>' } }, { ReplaceBlock: { slot: 1, html: '<div class="fo">hi</div>' } }, { ReplaceBlock: { slot: 2, html: '<tr><td>cell</td></tr>' } }],
      })
      const circle = svgHost.querySelector('circle')
      const foDiv = svgHost.querySelector('div.fo')
      const td = svgHost.querySelector('tbody tr td')
      const svgCheck = {
        circleIsSvg: circle instanceof SVGCircleElement,
        circleNs: circle?.namespaceURI,
        foIsHtml: foDiv instanceof HTMLDivElement,
        foNs: foDiv?.namespaceURI,
        tdIsCell: td instanceof HTMLTableCellElement,
      }
      svgPatcher.destroy()

      // #5.8: input-clear A -> B -> None clears clean input, protects dirty input
      const clearHost = document.createElement('div')
      clearHost.innerHTML = '<input id="clean-inp" data-kx-s="0" value="A"><input id="dirty-inp" data-kx-s="1" value="A">'
      stage.appendChild(clearHost)
      const clearPatcher = window.defined(window.Kxed?.viewPatcher)(clearHost, { initialSeq: 0 })
      const dirtyInp = window.element<HTMLInputElement>('#dirty-inp')
      dirtyInp.value = 'user-typed'
      dirtyInp.dispatchEvent(new Event('input', { bubbles: true }))
      clearPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetAttr: { slot: 0, name: 'value', value: 'B', force: false } }, { SetAttr: { slot: 1, name: 'value', value: 'B', force: false } }],
      })
      clearPatcher.applyFrame({
        base_seq: 1,
        next_seq: 2,
        templates: [],
        ops: [{ RemoveAttr: { slot: 0, name: 'value' } }, { RemoveAttr: { slot: 1, name: 'value' } }],
      })
      const cleanInp = window.element<HTMLInputElement>('#clean-inp')
      const morphHost = document.createElement('div')
      morphHost.innerHTML = '<input id="morph-inp" value="old">'
      stage.appendChild(morphHost)
      window.defined(window.Kxed?.patchDomTree)(morphHost, '<div><input id="morph-inp"></div>')
      const morphInp = window.element<HTMLInputElement>('#morph-inp')
      const inputClear = {
        cleanValue: cleanInp.value,
        cleanHasAttr: cleanInp.hasAttribute('value'),
        dirtyValue: dirtyInp.value,
        morphValue: morphInp.value,
        morphHasAttr: morphInp.hasAttribute('value'),
      }
      clearPatcher.destroy()

      // #6: atomic failure frames (ReplaceBlock + bad PatchChild, InsertBefore + bad Patch, and file input value)
      const repHost = document.createElement('div')
      repHost.innerHTML = '<!--kx:b:0--><p>old</p><!--/kx:b:0-->'
      stage.appendChild(repHost)
      const repBefore = repHost.innerHTML
      const repPatcher = window.defined(window.Kxed?.viewPatcher)(repHost, { initialSeq: 0 })
      const repRes = repPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ ReplaceBlock: { slot: 0, html: '<p>changed</p>' } }, { PatchChild: { slot: 0, ops: [{ SetText: { slot: 99, text: 'bad' } }] } }],
      })
      const repCheck = { ok: repRes.ok, seq: repPatcher.lastAppliedSeq, desynced: repPatcher.isDesynced, unchanged: repHost.innerHTML === repBefore }
      repPatcher.destroy()

      const insHost = document.createElement('div')
      insHost.innerHTML = '<ul><!--kx:b:0--><!--kx:k:1--><li><!--kx:t-->one<!--/kx:t--></li><!--/kx:k:1--><!--/kx:b:0--></ul>'
      stage.appendChild(insHost)
      const insBefore = insHost.innerHTML
      const insPatcher = window.defined(window.Kxed?.viewPatcher)(insHost, { initialSeq: 0 })
      const insRes = insPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [
          {
            KeyedList: {
              slot: 0,
              ops: [{ InsertBefore: { before_key: null, key: { UInt: 2 }, html: '<li>two</li>' } }, { Patch: { key: { UInt: 2 }, ops: [{ SetText: { slot: 99, text: 'bad' } }] } }],
            },
          },
        ],
      })
      const insCheck = { ok: insRes.ok, seq: insPatcher.lastAppliedSeq, desynced: insPatcher.isDesynced, unchanged: insHost.innerHTML === insBefore }
      insPatcher.destroy()

      const fileHost = document.createElement('div')
      fileHost.innerHTML = '<!--kx:t-->a<!--/kx:t--><input type="file" data-kx-s="1">'
      stage.appendChild(fileHost)
      const fileBefore = fileHost.innerHTML
      const filePatcher = window.defined(window.Kxed?.viewPatcher)(fileHost, { initialSeq: 0 })
      const fileRes = filePatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetText: { slot: 0, text: 'partial' } }, { SetAttr: { slot: 1, name: 'value', value: 'abc', force: false } }],
      })
      const fileNext = filePatcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: [{ SetText: { slot: 0, text: 'next' } }] })
      const fileCheck = {
        ok: fileRes.ok,
        nextReason: fileNext.ok ? null : fileNext.reason,
        seq: filePatcher.lastAppliedSeq,
        desynced: filePatcher.isDesynced,
        unchanged: fileHost.innerHTML === fileBefore,
      }
      filePatcher.destroy()

      // Perf regression 1: O(1) single-row update visits 0 keys via Map.prototype.keys
      const n = 1000
      let rowsHtml = ''
      for (let i = 0; i < n; i += 1) rowsHtml += `<!--kx:k:${i}--><tr><td><!--kx:t-->row-${i}<!--/kx:t--></td></tr><!--/kx:k:${i}-->`
      const perfHost = document.createElement('div')
      perfHost.innerHTML = `<table><tbody><!--kx:b:0-->${rowsHtml}<!--/kx:b:0--></tbody></table>`
      stage.appendChild(perfHost)
      const perfPatcher = window.defined(window.Kxed?.viewPatcher)(perfHost, { initialSeq: 0 })
      const normalKeys: Map<unknown, unknown>['keys'] = Reflect.get(Map.prototype, 'keys')
      let visits = 0
      let requests = 0
      let perfRes: ReturnType<typeof perfPatcher.applyFrame>
      try {
        // 替身返回生成器而不是 MapIterator，只能经 Reflect.set 装上。
        Reflect.set(Map.prototype, 'keys', function (this: Map<unknown, unknown>) {
          const it = normalKeys.call(this)
          if (this.size !== n) return it
          requests += 1
          return (function* () {
            for (const k of it) {
              visits += 1
              yield k
            }
          })()
        })
        perfRes = perfPatcher.applyFrame({
          base_seq: 0,
          next_seq: 1,
          templates: [],
          ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: 500 }, ops: [{ SetText: { slot: 0, text: 'row-500-updated' } }] } }] } }],
        })
      } finally {
        Map.prototype.keys = normalKeys
        perfPatcher.destroy()
      }
      const perfCellText = window.defined(perfHost.querySelectorAll('td')[500]).textContent

      return {
        dupDesynced,
        dupRes,
        crlfRes,
        crlfTexts,
        mixedBefore,
        mixedAfterMount,
        emSame,
        mixedAfterFullSync,
        mixedAfterSetText,
        tpl1,
        tpl2,
        svgCheck,
        inputClear,
        repCheck,
        insCheck,
        fileCheck,
        perf: { ok: perfRes.ok, visits, requests, text: perfCellText },
      }
    })

    await nextFrame(opened.page)
    expect(result.dupDesynced).toBe(true)
    expect(result.dupRes).toStrictEqual({ ok: false, reason: 'desynced' })
    expect(result.crlfRes).toStrictEqual({ ok: true, seq: 1 })
    expect(result.crlfTexts).toStrictEqual(['LF-1', 'cr', 'NUL-1', 'rep'])
    expect(result.mixedAfterMount).toBe(result.mixedBefore)
    expect(result.emSame).toBe(true)
    expect(result.mixedAfterFullSync).toBe('<p><!--kx:t-->C<em>Y</em>D<!--/kx:t--></p>')
    expect(result.mixedAfterSetText).toBe('plain-now')
    expect(result.tpl1).toStrictEqual({ title: 'new', text: 'v2' })
    expect(result.tpl2).toStrictEqual({ title: 'v3', text: 'v3' })
    expect(result.svgCheck).toStrictEqual({
      circleIsSvg: true,
      circleNs: 'http://www.w3.org/2000/svg',
      foIsHtml: true,
      foNs: 'http://www.w3.org/1999/xhtml',
      tdIsCell: true,
    })
    expect(result.inputClear).toStrictEqual({
      cleanValue: '',
      cleanHasAttr: false,
      dirtyValue: 'user-typed',
      morphValue: '',
      morphHasAttr: false,
    })
    expect(result.repCheck).toStrictEqual({ ok: false, seq: 0, desynced: true, unchanged: true })
    expect(result.insCheck).toStrictEqual({ ok: false, seq: 0, desynced: true, unchanged: true })
    expect(result.fileCheck).toStrictEqual({ ok: false, nextReason: 'desynced', seq: 0, desynced: true, unchanged: true })
    expect(result.perf).toStrictEqual({ ok: true, visits: 0, requests: 0, text: 'row-500-updated' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('#5.1/#5.2 跨 op 预校验共用 keyed 叠加层与模拟的 input type，整帧原子生效', async () => {
  const opened = await openPage(browser, '<div id="stage"></div>')
  try {
    const result = await opened.page.evaluate(() => {
      const stage = window.element('#stage')

      const removals = []
      for (let count = 1; count <= 7; count++) {
        for (let repeated = 1; repeated <= count; repeated++) {
          const host = document.createElement('div')
          const keys = Array.from({ length: count }, (_, i) => i + 1)
          host.innerHTML = `<!--kx:b:0-->${keys.map((key) => `<!--kx:k:${key}--><p>${key}</p><!--/kx:k:${key}-->`).join('')}<!--/kx:b:0-->`
          stage.appendChild(host)
          const before = host.innerHTML
          const patcher = window.defined(window.Kxed?.viewPatcher)(host, { initialSeq: count })
          const remove = (id: number) => ({ KeyedList: { slot: 0, ops: [{ Remove: { key: { UInt: id } } }] } })
          const frame = { base_seq: count, next_seq: count + 1, templates: [] }
          const attempt = patcher.applyFrame({ ...frame, ops: [...keys, repeated].map(remove) })
          const blocked = patcher.applyFrame({ ...frame, ops: [remove(1)] })
          const unchanged = host.innerHTML === before && patcher.lastAppliedSeq === count
          const recover = patcher.applyFrame({ base_seq: count, next_seq: count + 2, templates: [], ops: [{ FullSync: { html: '<p>recovered</p>' } }] })
          removals.push({ ok: attempt.ok, blockedReason: blocked.ok ? undefined : blocked.reason, unchanged, recovered: recover.ok && !patcher.isDesynced && host.textContent === 'recovered' })
          patcher.destroy()
          host.remove()
        }
      }

      // #5.1: separate KeyedList ops across ReplaceBlock generation reset succeed; duplicate InsertBefore fails atomically
      const genHost = document.createElement('div')
      genHost.innerHTML = '<!--kx:b:0--><!--kx:k:1--><p>v1</p><!--/kx:k:1--><!--/kx:b:0-->'
      stage.appendChild(genHost)
      const genPatcher = window.defined(window.Kxed?.viewPatcher)(genHost, { initialSeq: 0 })
      const genOk = genPatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ KeyedList: { slot: 0, ops: [{ Remove: { key: { UInt: 1 } } }] } }, { ReplaceBlock: { slot: 0, html: '<!--kx:k:1--><p>v2</p><!--/kx:k:1-->' } }, { KeyedList: { slot: 0, ops: [{ Remove: { key: { UInt: 1 } } }] } }],
      })
      const genAfter = genHost.innerHTML
      const ins2 = { KeyedList: { slot: 0, ops: [{ InsertBefore: { before_key: null, key: { UInt: 2 }, html: '<p>two</p>' } }] } }
      const dupInsRes = genPatcher.applyFrame({ base_seq: 1, next_seq: 2, templates: [], ops: [ins2, ins2] })
      const genCheck = {
        genOk: genOk.ok,
        dupInsOk: dupInsRes.ok,
        desynced: genPatcher.isDesynced,
        unchangedAfterDupIns: genHost.innerHTML === genAfter,
      }
      genPatcher.destroy()

      // #5.2: SetAttr(type, file) followed by SetAttr(value, new) rejected with zero DOM writes
      const typeHost = document.createElement('div')
      typeHost.innerHTML = '<input data-kx-s="0,1" type="text" value="old">'
      stage.appendChild(typeHost)
      const typeBefore = typeHost.innerHTML
      const inp = window.element<HTMLInputElement>('input', typeHost)
      const typePatcher = window.defined(window.Kxed?.viewPatcher)(typeHost, { initialSeq: 0 })
      const typeRes = typePatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ SetAttr: { slot: 0, name: 'type', value: 'file', force: false } }, { SetAttr: { slot: 1, name: 'value', value: 'new', force: false } }],
      })
      const typeBlocked = typePatcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: [{ SetAttr: { slot: 1, name: 'value', value: 'ok', force: false } }] })
      const typeCheck = {
        ok: typeRes.ok,
        seq: typePatcher.lastAppliedSeq,
        desynced: typePatcher.isDesynced,
        blockedReason: typeBlocked.ok ? null : typeBlocked.reason,
        type: inp.type,
        value: inp.value,
        htmlUnchanged: typeHost.innerHTML === typeBefore,
        recovered: false,
      }
      const typeRecover = typePatcher.applyFrame({ base_seq: 0, next_seq: 2, templates: [], ops: [{ FullSync: { html: '<input data-kx-s="0,1" type="text" value="fresh">' } }] })
      typeCheck.recovered = typeRecover.ok && !typePatcher.isDesynced && window.element<HTMLInputElement>('input', typeHost).value === 'fresh'
      typePatcher.destroy()

      // #5.2: RemoveAttr(type) or SetAttr(type, text) on file input allows subsequent SetAttr(value, new)
      const okTypeHost = document.createElement('div')
      okTypeHost.innerHTML = '<input data-kx-s="0,1" type="file"><input data-kx-s="2,3" type="file">'
      stage.appendChild(okTypeHost)
      const okTypePatcher = window.defined(window.Kxed?.viewPatcher)(okTypeHost, { initialSeq: 0 })
      const okTypeRes = okTypePatcher.applyFrame({
        base_seq: 0,
        next_seq: 1,
        templates: [],
        ops: [{ RemoveAttr: { slot: 0, name: 'type' } }, { SetAttr: { slot: 1, name: 'value', value: 'from-remove', force: false } }, { SetAttr: { slot: 2, name: 'type', value: 'text', force: false } }, { SetAttr: { slot: 3, name: 'value', value: 'from-set', force: false } }],
      })
      const [i0, i1] = okTypeHost.querySelectorAll('input')
      const okTypeCheck = { ok: okTypeRes.ok, t0: i0.type, v0: i0.value, t1: i1.type, v1: i1.value }
      okTypePatcher.destroy()

      return { removals, genCheck, typeCheck, okTypeCheck }
    })

    await nextFrame(opened.page)
    expect(result.removals.length).toBe(28)
    for (const removal of result.removals) expect(removal).toStrictEqual({ ok: false, blockedReason: 'desynced', unchanged: true, recovered: true })
    expect(result.genCheck).toStrictEqual({ genOk: true, dupInsOk: false, desynced: true, unchangedAfterDupIns: true })
    expect(result.typeCheck).toStrictEqual({
      ok: false,
      seq: 0,
      desynced: true,
      blockedReason: 'desynced',
      type: 'text',
      value: 'old',
      htmlUnchanged: true,
      recovered: true,
    })
    expect(result.okTypeCheck).toStrictEqual({ ok: true, t0: 'text', v0: 'from-remove', t1: 'text', v1: 'from-set' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
