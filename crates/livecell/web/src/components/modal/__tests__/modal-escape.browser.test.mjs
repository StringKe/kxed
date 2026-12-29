import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from '#tests/real-browser'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const PATH = '$ui:modal:rename:1'
const PANEL = `
  <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-init="panelReady()" x-on:keydown.tab="trap($event)">
    <input id="draft" value="原值">
    <div x-data="kxedDisclosure()" x-on:keydown.escape="escape($event)">
      <button id="more" type="button" x-ref="trigger" x-on:click="toggle()">更多</button>
      <div id="popover" x-ref="panel" x-show="open">选项</div>
    </div>
  </div>`

// 与 Rust 输出一致：面板只在服务端记着打开时渲染，打开后由这次回传的重绘取回。
function region(backdrop, open) {
  return `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
    <div x-data="kxedDisclosure({trigger:'kxedActionTrigger',path:'${PATH}',open:${open}})">
      <button id="open" type="button" x-ref="kxedActionTrigger" x-on:click="show('entry')">改名</button>
      <input type="hidden" x-ref="kxedModalState" data-livecell-model="field:${PATH}" data-livecell-debounce="0" value="${open}">
      <div id="modal" class="kxed-modal" data-livecell-key="modal:rename:1" data-kxed-backdrop-close="${backdrop}" x-show="open" x-bind:data-kxed-open="open" x-cloak x-on:keydown.escape.window="escape($event)">
        <div class="kxed-modal-backdrop" data-kxed-backdrop-close="${backdrop}"></div>
        ${open ? PANEL : ''}
      </div>
    </div>
  </main>`
}

async function open(backdrop) {
  const caps = { protocol: 1, transport: ['post'] }
  const opened = await openPage(browser, region(backdrop, false), { files: { '/live': { type: 'application/json', body: JSON.stringify(caps) } } })
  let revision = 1
  await opened.page.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: caps })
    const payload = route.request().postDataJSON()
    const effects = [{ kind: 'morph', target: 'p', html: region(backdrop, true) }]
    return route.fulfill({ json: { version: 1, page: 'p', revision: ++revision, event_id: payload.event_id, returns: [], assets: [], effects } })
  })
  await opened.page.click('#open')
  await reaches(opened.page, '', 'draft')
  return opened
}

// 允许点遮罩关闭与否不影响 Escape，只有改动过且没有显式放行时才拦下。
test.each([
  ['', true],
  ['false', true],
  ['true', false],
])(
  '弹窗 data-kxed-backdrop-close="%s"：没改动按 Escape 关闭，有改动时拦下 = %s',
  async (backdrop, guarded) => {
    const clean = await open(backdrop)
    try {
      await clean.page.keyboard.press('Escape')
      await reaches(clean.page, '#modal', false)
      assert.deepEqual(await clean.failures(), [])
    } finally {
      await clean.close()
    }

    const dirty = await open(backdrop)
    try {
      await dirty.page.fill('#draft', '新值')
      await dirty.page.keyboard.press('Escape')
      if (guarded) assert.equal(await dirty.page.getAttribute('#modal', 'data-kxed-backdrop-blocked'), 'true')
      await reaches(dirty.page, '#modal', guarded)
      assert.deepEqual(await dirty.failures(), [])
    } finally {
      await dirty.close()
    }
  },
  30_000,
)

test('改动过的弹窗里开着浮层时，Escape 先关浮层，再按一次才提示', async () => {
  const { page, failures, close } = await open('')
  try {
    await page.fill('#draft', '新值')
    await page.click('#more')
    await reaches(page, '#popover', true)
    await page.keyboard.press('Escape')
    await reaches(page, '#popover', false)
    assert.equal(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked'), null)
    await page.keyboard.press('Escape')
    assert.equal(await page.getAttribute('#modal', 'data-kxed-backdrop-blocked'), 'true')
    await reaches(page, '#modal', true)
    assert.deepEqual(await failures(), [])
  } finally {
    await close()
  }
})
