import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

test('padding variables set on an outer container override each component default', async () => {
  const body = `
    <div style="--kxed-surface-pad: 7px; --kxed-card-pad: 9px">
      <section id="section" class="kxed-section" data-kxed-surface="card">text</section>
      <div class="kxed-card" data-kxed-surface="card"><div id="card" class="kxed-card-body">text</div></div>
    </div>
    <div style="--kxed-collapse-pad-x: 11px">
      <div class="kxed-collapse"><details class="kxed-collapse-panel" open><summary id="outer" class="kxed-collapse-header">a</summary>
        <div class="kxed-collapse-body"><div class="kxed-collapse"><details class="kxed-collapse-panel" open><summary id="inner" class="kxed-collapse-header">b</summary></details></div></div>
      </details></div>
    </div>`
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'card.css', 'collapse.css', 'surface.css') } },
  })
  try {
    const padding = await opened.page.evaluate(() => ['section', 'card', 'outer', 'inner'].map((id) => getComputedStyle(document.getElementById(id)).paddingLeft))
    assert.deepEqual(padding.slice(0, 3), ['7px', '9px', '11px'])
    // 嵌套的折叠组回到默认内边距，不继承外层组的赋值。
    assert.notEqual(padding[3], '11px')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('containers inside another container keep their own padding', async () => {
  const body = `
    <div class="kxed-fly"><div class="kxed-resource-page-body">
      <div id="detail" class="kxed-infolist" data-kxed-surface="auto">
        <section id="nested" class="kxed-section" data-kxed-surface="card">text</section>
      </div>
    </div></div>
    <div class="kxed-card" data-kxed-surface="card"><div class="kxed-card-body">
      <fieldset id="group" class="kxed-fieldset" data-kxed-surface="card"><div id="bleed" class="kxed-card-section">text</div></fieldset>
    </div></div>`
  const opened = await openPage(browser, body, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'layouts.css', 'surface.css', 'card.css', 'admin.css') } },
  })
  try {
    await opened.page.setViewportSize({ width: 390, height: 800 })
    const read = await opened.page.evaluate(() => {
      const style = (id) => getComputedStyle(document.getElementById(id))
      return { detail: style('detail').paddingLeft, nested: style('nested').paddingLeft, group: style('group').paddingLeft, bleed: style('bleed').marginLeft }
    })
    // 手机宽度的详情页只收窄最外层，里面的分节不跟着变。
    assert.equal(read.detail, '16px')
    assert.equal(read.nested, '24px')
    // CardSection 外扩的量等于它所在那一层的内边距。
    assert.equal(read.bleed, `-${read.group}`)
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
