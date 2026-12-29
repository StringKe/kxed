import type { WirePatchOp } from '#runtime/protocol/index'
import { expect } from 'vite-plus/test'
import { defined } from '#tests/defined'

interface EdgeCase {
  name: string
  before: string
  ops: WirePatchOp[]
  expected: string
  textareaValue?: string
}

function nestedListCases() {
  const edgeCases: EdgeCase[] = []
  for (let depth = 1; depth <= 3; depth++) {
    for (let count = 1; count <= 6; count++) {
      const keys = Array.from({ length: count }, (_, i) => i + 1)
      const rows = keys.map((key) => `<!--kx:k:${key}--><li><!--kx:t-->${key}<!--/kx:t--></li><!--/kx:k:${key}-->`).join('')
      const before = `<ul>${'<!--kx:b:0-->'.repeat(depth + 1)}${rows}${'<!--/kx:b:0-->'.repeat(depth + 1)}</ul>`
      for (const target of keys) {
        let ops: WirePatchOp[] = [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: target }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }]
        for (let i = 0; i < depth; i++) ops = [{ PatchChild: { slot: 0, ops } }]
        const expected = `<ul>${keys.map((key) => `<li>${key === target ? 'changed' : key}</li>`).join('')}</ul>`
        edgeCases.push({ name: `nested-${depth}-${count}-${target}`, before, ops, expected })
      }
    }
  }
  return edgeCases
}

export const REPORT_EDGE_CASES: EdgeCase[] = [
  ...nestedListCases(),
  {
    name: 'list-in-if',
    before: '<ul><!--kx:b:0--><!--kx:b:0--><!--kx:k:1--><li><!--kx:t-->A<!--/kx:t--></li><!--/kx:k:1--><!--kx:k:2--><li><!--kx:t-->B<!--/kx:t--></li><!--/kx:k:2--><!--kx:k:3--><li><!--kx:t-->C<!--/kx:t--></li><!--/kx:k:3--><!--/kx:b:0--><!--/kx:b:0--></ul>',
    ops: [{ PatchChild: { slot: 0, ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: 3 }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }] } }],
    expected: '<ul><li>A</li><li>B</li><li>changed</li></ul>',
  },
  {
    name: 'string-ampersand',
    before: '<ul><!--kx:b:0--><!--kx:k:A&B--><li><!--kx:t-->one<!--/kx:t--></li><!--/kx:k:A&B--><!--/kx:b:0--></ul>',
    ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { Str: 'A&B' }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }],
    expected: '<ul><li>changed</li></ul>',
  },
  {
    name: 'entity-pair',
    before: '<ul><!--kx:b:0--><!--kx:k:&--><li><!--kx:t-->one<!--/kx:t--></li><!--/kx:k:&--><!--kx:k:&amp;--><li><!--kx:t-->two<!--/kx:t--></li><!--/kx:k:&amp;--><!--/kx:b:0--></ul>',
    ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { Str: '&amp;' }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }],
    expected: '<ul><li>one</li><li>changed</li></ul>',
  },
  {
    name: 'percent-encoded-keys',
    before: '<ul><!--kx:b:0--><!--kx:k:%2D42--><li><!--kx:t-->neg<!--/kx:t--></li><!--/kx:k:%2D42--><!--kx:k:%2D%2D%3E--><li><!--kx:t-->arrow<!--/kx:t--></li><!--/kx:k:%2D%2D%3E--><!--kx:k:%252D--><li><!--kx:t-->pct<!--/kx:t--></li><!--/kx:k:%252D--><!--/kx:b:0--></ul>',
    ops: [
      {
        KeyedList: {
          slot: 0,
          ops: [{ Patch: { key: { Int: -42 }, ops: [{ SetText: { slot: 0, text: 'neg-ok' } }] } }, { Patch: { key: { Str: '-->' }, ops: [{ SetText: { slot: 0, text: 'arrow-ok' } }] } }, { Patch: { key: { Str: '%2D' }, ops: [{ SetText: { slot: 0, text: 'pct-ok' } }] } }],
        },
      },
    ],
    expected: '<ul><li>neg-ok</li><li>arrow-ok</li><li>pct-ok</li></ul>',
  },
  {
    name: 'bool-key',
    before: '<ul><!--kx:b:0--><!--kx:k:true--><li><!--kx:t-->yes<!--/kx:t--></li><!--/kx:k:true--><!--kx:k:false--><li><!--kx:t-->no<!--/kx:t--></li><!--/kx:k:false--><!--/kx:b:0--></ul>',
    ops: [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { Str: 'false' }, ops: [{ SetText: { slot: 0, text: 'changed' } }] } }] } }],
    expected: '<ul><li>yes</li><li>changed</li></ul>',
  },
  {
    name: 'branch-with-live-key',
    before: '<div><!--kx:b:0--><span data-livecell-key="name"><!--kx:t-->first<!--/kx:t--></span><!--/kx:b:0--></div>',
    ops: [{ PatchChild: { slot: 0, ops: [{ SetText: { slot: 0, text: 'second' } }] } }],
    expected: '<div><span data-livecell-key="name">second</span></div>',
  },
  {
    name: 'textarea-dynamic',
    before: '<article><textarea data-kx-s="0">first</textarea><p><!--kx:t-->tail<!--/kx:t--></p></article>',
    ops: [{ SetText: { slot: 0, text: 'second' } }],
    expected: '<article><textarea data-kx-s="0">second</textarea><p>tail</p></article>',
    textareaValue: 'second',
  },
  {
    name: 'ordinary-branch',
    before: '<article><header>H</header><!--kx:b:0--><span><!--kx:t-->A<!--/kx:t--></span><!--/kx:b:0--></article>',
    ops: [{ ReplaceBlock: { slot: 0, html: '<p><!--kx:t-->B<!--/kx:t--></p>' } }],
    expected: '<article><header>H</header><p>B</p></article>',
  },
  {
    name: 'auto-plain',
    before: '<div><p><!--kx:t-->A<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>',
    ops: [{ SetText: { slot: 0, text: 'A2 & C' } }],
    expected: '<div><p>A2 &amp; C</p><p>B</p></div>',
  },
  {
    name: 'auto-template',
    before: '<div><template><i title="hidden" data-kx-s="0"></i></template><p><!--kx:t-->A<!--/kx:t--></p><p><!--kx:t-->B<!--/kx:t--></p></div>',
    ops: [{ SetText: { slot: 1, text: 'A2' } }],
    expected: '<div><template><i title="hidden" data-kx-s="0"></i></template><p>A2</p><p>B</p></div>',
  },
]

export const EMPTY_FULL_SYNC_CASES = [
  {
    name: 'dynamic-raw',
    before: '<article><header>title</header><p><!--kx:t--><em>old</em><!--/kx:t--></p></article>',
    beforeClean: '<article><header>title</header><p><em>old</em></p></article>',
    fullHtml: '<article><header>title</header><p><!--kx:t--><em>new</em><!--/kx:t--></p></article>',
    expected: '<article><header>title</header><p><em>new</em></p></article>',
  },
  {
    name: 'template-change',
    before: '<div>before</div>',
    beforeClean: '<div>before</div>',
    fullHtml: '<span>after</span>',
    expected: '<span>after</span>',
  },
  {
    name: 'snapshot-raw',
    before: '<section><h1>Keep</h1><article><!--kx:t--><b>old</b><!--/kx:t--></article></section>',
    beforeClean: '<section><h1>Keep</h1><article><b>old</b></article></section>',
    fullHtml: '<section><h1>Keep</h1><article><!--kx:t--><b>new</b><!--/kx:t--></article></section>',
    expected: '<section><h1>Keep</h1><article><b>new</b></article></section>',
  },
]

export function evalReportBoundaries({ edgeCases, fullSyncCases }: { edgeCases: EdgeCase[]; fullSyncCases: typeof EMPTY_FULL_SYNC_CASES }) {
  const clean = (el: Element) => el.innerHTML.replace(/<!--[\s\S]*?-->/g, '')
  const makeRoot = (html: string) => {
    const el = document.createElement('div')
    el.innerHTML = html
    document.body.appendChild(el)
    return el
  }

  const edgeResults = edgeCases.map((item) => {
    const root = makeRoot(item.before)
    const patcher = window.defined(window.Kxed?.viewPatcher)(root, { initialSeq: 0 })
    try {
      const outcome = patcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: item.ops })
      return {
        name: item.name,
        outcome,
        got: clean(root),
        expected: item.expected,
        textareaValue: root.querySelector('textarea')?.value ?? null,
        expectedTextarea: item.textareaValue ?? null,
      }
    } finally {
      patcher.destroy()
      root.remove()
    }
  })

  const emptySyncResults = fullSyncCases.map((item) => {
    const root = makeRoot(item.before)
    const patcher = window.defined(window.Kxed?.viewPatcher)(root, { initialSeq: 0 })
    try {
      const emptyRes = patcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: [{ FullSync: { html: '' } }] })
      const afterEmpty = clean(root)
      const seqAfterEmpty = patcher.lastAppliedSeq
      const desyncedAfterEmpty = patcher.isDesynced
      const fullRes = patcher.applyFrame({ base_seq: 0, next_seq: 2, templates: [], ops: [{ FullSync: { html: item.fullHtml } }] })
      return {
        name: item.name,
        emptyRes,
        afterEmpty,
        beforeClean: item.beforeClean,
        seqAfterEmpty,
        desyncedAfterEmpty,
        fullRes,
        afterFull: clean(root),
        expected: item.expected,
      }
    } finally {
      patcher.destroy()
      root.remove()
    }
  })

  const runRecovery = (mode: 'control' | 'nested' | 'keyed') => {
    const html =
      mode === 'keyed'
        ? '<ul><!--kx:b:0--><!--kx:k:1--><li><!--kx:t-->child<!--/kx:t--></li><!--/kx:k:1--><!--/kx:b:0--></ul><p><!--kx:t-->tail<!--/kx:t--></p>'
        : '<div>' + (mode === 'nested' ? '<!--kx:b:0-->' : '') + '<p><!--kx:t-->child<!--/kx:t--></p>' + (mode === 'nested' ? '<!--/kx:b:0-->' : '') + '<p><!--kx:t-->tail<!--/kx:t--></p></div>'
    const root = makeRoot(html)
    const patcher = window.defined(window.Kxed?.viewPatcher)(root, { initialSeq: 0 })
    const badOps: WirePatchOp[] = [{ SetText: { slot: 0, text: 'partial' } }, { SetText: { slot: 99, text: 'bad' } }]
    const step1Ops: WirePatchOp[] = mode === 'nested' ? [{ PatchChild: { slot: 0, ops: badOps } }] : mode === 'keyed' ? [{ KeyedList: { slot: 0, ops: [{ Patch: { key: { UInt: 1 }, ops: badOps } }] } }] : badOps
    try {
      const s1 = patcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: step1Ops })
      const html1 = clean(root)
      const s2 = patcher.applyFrame({ base_seq: 0, next_seq: 1, templates: [], ops: [{ SetText: { slot: 1, text: 'wrongly-accepted' } }] })
      const html2 = clean(root)
      const s3 = patcher.applyFrame({
        base_seq: 0,
        next_seq: 4,
        templates: [],
        ops: [{ FullSync: { html: '<div><!--kx:b:0--><p><!--kx:t-->restored<!--/kx:t--></p><!--/kx:b:0--></div>' } }],
      })
      const s4 = patcher.applyFrame({ base_seq: 4, next_seq: 5, templates: [], ops: [{ PatchChild: { slot: 0, ops: [{ SetText: { slot: 0, text: 'restored-edited' } }] } }] })
      return { mode, s1, html1, s2, html2, s3, s4, html4: clean(root), desyncedEnd: patcher.isDesynced }
    } finally {
      patcher.destroy()
      root.remove()
    }
  }

  // Extended boundaries: list-with-branch, bool props, attr re-update, ReplaceBlock rebuild, MoveBefore focus+scope
  const extRoot = makeRoot(
    '<div><input id="ext-in" data-kx-s="0,1" type="checkbox" data-tag="v1"><ul><!--kx:b:2--><!--kx:k:a--><li><!--kx:b:0--><span><!--kx:t-->a0<!--/kx:t--></span><!--/kx:b:0--><input id="mv-a" value="ka"></li><!--/kx:k:a--><!--kx:k:b--><li><!--kx:b:0--><span><!--kx:t-->b0<!--/kx:t--></span><!--/kx:b:0--><input id="mv-b" value="kb"></li><!--/kx:k:b--><!--/kx:b:2--></ul></div>',
  )
  const extPatcher = window.defined(window.Kxed?.viewPatcher)(extRoot, { initialSeq: 0 })
  let ext
  try {
    const r1 = extPatcher.applyFrame({
      base_seq: 0,
      next_seq: 1,
      templates: [],
      ops: [
        { SetAttr: { slot: 0, name: 'data-tag', value: 'v2', force: false } },
        { SetBoolProp: { slot: 1, name: 'disabled', enabled: true } },
        { SetBoolProp: { slot: 1, name: 'checked', enabled: true } },
        { KeyedList: { slot: 2, ops: [{ Patch: { key: { Str: 'b' }, ops: [{ ReplaceBlock: { slot: 0, html: '<em><!--kx:t-->b1<!--/kx:t--></em>' } }] } }] } },
      ],
    })
    const mvB = window.element<HTMLInputElement>('#mv-b')
    mvB.focus()
    mvB.setSelectionRange(1, 2)
    const r2 = extPatcher.applyFrame({
      base_seq: 1,
      next_seq: 2,
      templates: [],
      ops: [
        { SetAttr: { slot: 0, name: 'data-tag', value: 'v3', force: false } },
        { SetBoolProp: { slot: 1, name: 'disabled', enabled: false } },
        {
          KeyedList: {
            slot: 2,
            ops: [{ MoveBefore: { key: { Str: 'b' }, before_key: { Str: 'a' } } }, { Patch: { key: { Str: 'b' }, ops: [{ PatchChild: { slot: 0, ops: [{ SetText: { slot: 0, text: 'b2' } }] } }] } }],
          },
        },
      ],
    })
    const extIn = window.element<HTMLInputElement>('#ext-in')
    ext = {
      r1,
      r2,
      tag: extIn.getAttribute('data-tag'),
      disabled: extIn.disabled,
      hasDisabledAttr: extIn.hasAttribute('disabled'),
      checked: extIn.checked,
      focusKept: document.activeElement === mvB,
      selStart: mvB.selectionStart,
      firstLi: clean(window.element('li', extRoot)),
    }
  } finally {
    extPatcher.destroy()
    extRoot.remove()
  }

  return {
    edgeResults,
    emptySyncResults,
    recovery: [runRecovery('control'), runRecovery('nested'), runRecovery('keyed')],
    ext,
  }
}

export function expectReportBoundaries(res: ReturnType<typeof evalReportBoundaries>) {
  for (const item of res.edgeResults) {
    expect(item.outcome, `${item.name}：应用补丁的结果`).toStrictEqual({ ok: true, seq: 1 })
    expect(item.got, `${item.name}：补丁后的 DOM`).toBe(item.expected)
    if (item.expectedTextarea !== null) expect(item.textareaValue, `${item.name}：textarea 的值`).toBe(item.expectedTextarea)
  }
  for (const item of res.emptySyncResults) {
    expect(item.emptyRes, `${item.name}：空的 FullSync 应被拒绝`).toStrictEqual({ ok: false, reason: 'empty_full_sync' })
    expect(item.afterEmpty, `${item.name}：空的 FullSync 不应改动 DOM`).toBe(item.beforeClean)
    expect(item.seqAfterEmpty).toBe(0)
    expect(item.desyncedAfterEmpty).toBe(true)
    expect(item.fullRes).toStrictEqual({ ok: true, seq: 2 })
    expect(item.afterFull).toBe(item.expected)
  }
  for (const rec of res.recovery) {
    expect(rec.s1, `${rec.mode}：第 1 步应失败`).toStrictEqual({ ok: false, reason: 'op_failed' })
    expect(rec.html1.includes('partial'), `${rec.mode}：预先校验不通过时不应写入一部分`).toBe(false)
    expect(rec.s2, `${rec.mode}：第 2 步应保持失步`).toStrictEqual({ ok: false, reason: 'desynced' })
    expect(rec.html2).toBe(rec.html1)
    expect(rec.s3).toStrictEqual({ ok: true, seq: 4 })
    expect(rec.s4).toStrictEqual({ ok: true, seq: 5 })
    expect(rec.html4).toBe('<div><p>restored-edited</p></div>')
    expect(rec.desyncedEnd).toBe(false)
  }
  const ext = defined(res.ext, '扩展边界结果')
  expect(ext.r1).toStrictEqual({ ok: true, seq: 1 })
  expect(ext.r2).toStrictEqual({ ok: true, seq: 2 })
  expect(ext.tag).toBe('v3')
  expect(ext.disabled).toBe(false)
  expect(ext.hasDisabledAttr).toBe(false)
  expect(ext.checked).toBe(true)
  expect(ext.focusKept).toBe(true)
  expect(ext.selStart).toBe(1)
  expect(ext.firstLi).toBe('<em>b2</em><input id="mv-b" value="kb">')
}
