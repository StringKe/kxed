import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

function island(id, kind, payload = '{"n":1}', extra = '') {
  return `<div class="kxed-island" data-livecell-key="island:${id}" data-livecell-island-id="${id}" data-livecell-island-kind="${kind}" data-livecell-island-hash="h1" data-livecell-island-error="加载不了 ${id}" ${extra}><script type="application/json" data-livecell-island-payload="">${payload}</script><div class="kxed-island-mount" data-livecell-key="island-mount:${id}" data-livecell-ignore=""></div></div>`
}

const page = (body) => `<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="0">${body}<p id="rest">rest of page</p></main>`

// 记录出现过的每一条错误，包括一闪而过的。
const record = () => {
  window.WebSocket = undefined
  window.__seen = []
  window.__reported = []
  window.addEventListener('livecell:error', (event) => {
    const message = String(event.detail?.message ?? event.detail)
    // 夹具撤掉了 WebSocket，传输层的报错与岛屿无关。
    if (!message.includes('WebSocket')) window.__reported.push(message)
  })
  new MutationObserver(() => {
    for (const node of document.querySelectorAll('.kxed-island-error')) if (!window.__seen.includes(node.textContent)) window.__seen.push(node.textContent)
  }).observe(document, { childList: true, subtree: true })
}

// 缺驱动的宽限期（islands.ts 的 1000ms 定时器）由用例放行，机器快慢都不影响注册与超时的先后。
const holdGrace = () => {
  window.__grace = []
  const real = window.setTimeout
  window.setTimeout = (handler, delay, ...rest) => (delay === 1_000 ? (window.__grace.push(handler), -1) : real(handler, delay, ...rest))
}

const expireGrace = async (tab) => {
  await tab.waitForFunction(() => window.__grace.length > 0)
  await tab.evaluate(() => {
    for (const handler of window.__grace.splice(0)) handler()
  })
}

const style = (name) => ({ type: 'text/css', body: readFileSync(ASSETS + name, 'utf8') })

function open(body, options = {}) {
  return openPage(browser, page(body), {
    init: `(${String(record)})(); (${String(holdGrace)})()`,
    head: '<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/tokens-components.css"><link rel="stylesheet" href="/island.css">',
    ...options,
    files: {
      '/tokens.css': style('tokens.css'),
      '/tokens-components.css': style('tokens-components.css'),
      '/island.css': style('island.css'),
      '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
      ...options.files,
    },
  })
}

const errorOf = async (tab, id) => {
  const error = tab.locator(`[data-livecell-island-id="${id}"] .kxed-island-error[role="alert"]`)
  await error.waitFor()
  return error.textContent()
}

test('a missing driver and a 404 driver script show the localized error without touching the rest of the page', async () => {
  const opened = await open(`${island('gone', 'nobody')}${island('lost', 'from-404')}`, { application: '<script defer src="/missing-driver.js"></script>' })
  try {
    const tab = opened.page
    // 宽限期内是占位而不是错误。
    const placeholder = await tab.evaluate(() => {
      const mount = document.querySelector('[data-livecell-island-id="gone"] .kxed-island-mount')
      return { height: mount.getBoundingClientRect().height, painted: getComputedStyle(mount).backgroundColor !== 'rgba(0, 0, 0, 0)', errors: window.__seen.length }
    })
    assert.ok(placeholder.height > 0 && placeholder.painted, JSON.stringify(placeholder))
    assert.equal(placeholder.errors, 0)

    await expireGrace(tab)
    assert.equal(await errorOf(tab, 'gone'), '加载不了 gone')
    assert.equal(await errorOf(tab, 'lost'), '加载不了 lost')
    assert.equal(await tab.textContent('#rest'), 'rest of page')
    assert.deepEqual((await tab.evaluate(() => window.__reported)).sort(), ['Livecell island driver is not registered: from-404', 'Livecell island driver is not registered: nobody'])

    // 迟到的驱动注册后错误撤掉，正常挂载。
    await tab.evaluate(() => window.$kxed.registerIsland('nobody', { mount: (el) => el.append('mounted') }))
    assert.equal(await tab.textContent('[data-livecell-island-id="gone"] .kxed-island-mount'), 'mounted')
  } finally {
    await opened.close()
  }
})

test('a driver registered shortly after load mounts without ever flashing an error', async () => {
  const opened = await open(island('late', 'late'))
  try {
    const tab = opened.page
    // mount 不往槽里加节点时，占位靠 ready 属性撤掉。
    await tab.evaluate(() => window.$kxed.registerIsland('late', { mount: () => null }))
    await expireGrace(tab)
    const state = await tab.evaluate(() => ({
      seen: window.__seen,
      reported: window.__reported,
      background: getComputedStyle(document.querySelector('.kxed-island-mount')).backgroundColor,
    }))
    assert.deepEqual(state, { seen: [], reported: [], background: 'rgba(0, 0, 0, 0)' })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('mount throwing, update throwing and ctx.fail replace only that island, and new data mounts afresh', async () => {
  const opened = await open(`${island('boom', 'boom')}${island('flaky', 'flaky')}${island('later', 'later')}${island('bad', 'flaky', '{oops')}`)
  try {
    const tab = opened.page
    const calls = () => tab.evaluate(() => window.__calls)
    await tab.evaluate(() => {
      window.__calls = []
      window.$kxed.registerIsland('boom', {
        mount(el) {
          window.__calls.push('boom:mount')
          el.append('half drawn')
          throw new Error('mount exploded')
        },
      })
      window.$kxed.registerIsland('flaky', {
        mount(el, payload) {
          window.__calls.push(`flaky:mount:${payload.n}`)
          el.append(`n=${payload.n}`)
          return { el }
        },
        update(_instance, payload) {
          window.__calls.push(`flaky:update:${payload.n}`)
          throw new Error('update exploded')
        },
        unmount() {
          window.__calls.push('flaky:unmount')
        },
      })
      window.$kxed.registerIsland('later', {
        mount(el, _payload, ctx) {
          el.append('waiting')
          window.__ctx = ctx
          return {}
        },
        unmount() {
          window.__calls.push('later:unmount')
        },
      })
    })
    assert.equal(await errorOf(tab, 'boom'), '加载不了 boom')
    assert.equal(await errorOf(tab, 'bad'), '加载不了 bad')
    assert.equal(await tab.textContent('[data-livecell-island-id="boom"] .kxed-island-mount'), '加载不了 boom')

    await tab.evaluate(() => window.__ctx.fail(new Error('library never came')))
    assert.equal(await errorOf(tab, 'later'), '加载不了 later')

    const change = (hash, n) =>
      tab.evaluate(
        ([nextHash, value]) => {
          const root = document.querySelector('[data-livecell-island-id="flaky"]')
          root.setAttribute('data-livecell-island-hash', nextHash)
          root.querySelector('script').textContent = JSON.stringify({ n: value })
          // 重新注册任意驱动即触发一次 reconcile，与 morph.updated 走同一条同步路径。
          window.$kxed.registerIsland('tick', { mount: () => null })
        },
        [hash, n],
      )
    await change('h2', 2)
    assert.equal(await errorOf(tab, 'flaky'), '加载不了 flaky')
    await change('h2', 2)
    assert.deepEqual(await calls(), ['boom:mount', 'flaky:mount:1', 'later:unmount', 'flaky:update:2', 'flaky:unmount'])

    await change('h3', 3)
    assert.equal(await tab.textContent('[data-livecell-island-id="flaky"] .kxed-island-mount'), 'n=3')
    assert.equal(await tab.textContent('#rest'), 'rest of page')
    assert.equal((await tab.evaluate(() => window.__reported)).length, 4)
  } finally {
    await opened.close()
  }
})

test('the ECharts driver reports an error when the chart library never loads', async () => {
  const opened = await open(island('chart', 'kxed.echarts', '{"option":{},"meta":{},"renderer":"canvas","theme":"auto","ariaLabel":"c","events":{}}'), {
    // 驱动按 50ms 间隔等库，压到 0ms 只缩短等待，重试次数不变。
    init: () => {
      window.WebSocket = undefined
      const real = window.setTimeout
      window.setTimeout = (handler, delay, ...rest) => real(handler, delay === 50 ? 0 : delay, ...rest)
    },
    application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/echarts-driver.js"></script>',
    files: { '/echarts-driver.js': { type: 'text/javascript', body: await bundle('src/entries/echarts-driver.ts') } },
  })
  try {
    assert.equal(await errorOf(opened.page, 'chart'), '加载不了 chart')
  } finally {
    await opened.close()
  }
})
