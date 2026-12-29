import { readFileSync } from 'node:fs'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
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

it('缺驱动或驱动脚本 404 时显示本地化错误，页面其余部分不受影响', async () => {
  const opened = await open(`${island('gone', 'nobody')}${island('lost', 'from-404')}`, { application: '<script defer src="/missing-driver.js"></script>' })
  try {
    const tab = opened.page
    // 宽限期内是占位而不是错误。
    const placeholder = await tab.evaluate(() => {
      const mount = document.querySelector('[data-livecell-island-id="gone"] .kxed-island-mount')
      return { height: mount.getBoundingClientRect().height, painted: getComputedStyle(mount).backgroundColor !== 'rgba(0, 0, 0, 0)', errors: window.__seen.length }
    })
    expect(placeholder.height > 0 && placeholder.painted, JSON.stringify(placeholder)).toBeTruthy()
    expect(placeholder.errors).toBe(0)

    await expireGrace(tab)
    expect(await errorOf(tab, 'gone')).toBe('加载不了 gone')
    expect(await errorOf(tab, 'lost')).toBe('加载不了 lost')
    expect(await tab.textContent('#rest')).toBe('rest of page')
    expect((await tab.evaluate(() => window.__reported)).sort()).toStrictEqual(['Livecell island driver is not registered: from-404', 'Livecell island driver is not registered: nobody'])

    // 迟到的驱动注册后错误撤掉，正常挂载。
    await tab.evaluate(() => window.$kxed.registerIsland('nobody', { mount: (el) => el.append('mounted') }))
    expect(await tab.textContent('[data-livecell-island-id="gone"] .kxed-island-mount')).toBe('mounted')
  } finally {
    await opened.close()
  }
})

it('加载后不久才注册驱动时正常挂载，期间不闪出错误', async () => {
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
    expect(state).toStrictEqual({ seen: [], reported: [], background: 'rgba(0, 0, 0, 0)' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('mount 抛错、update 抛错与 ctx.fail 只替换出错的那个岛屿，新数据到来时重新挂载', async () => {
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
    expect(await errorOf(tab, 'boom')).toBe('加载不了 boom')
    expect(await errorOf(tab, 'bad')).toBe('加载不了 bad')
    expect(await tab.textContent('[data-livecell-island-id="boom"] .kxed-island-mount')).toBe('加载不了 boom')

    await tab.evaluate(() => window.__ctx.fail(new Error('library never came')))
    expect(await errorOf(tab, 'later')).toBe('加载不了 later')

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
    expect(await errorOf(tab, 'flaky')).toBe('加载不了 flaky')
    await change('h2', 2)
    expect(await calls()).toStrictEqual(['boom:mount', 'flaky:mount:1', 'later:unmount', 'flaky:update:2', 'flaky:unmount'])

    await change('h3', 3)
    expect(await tab.textContent('[data-livecell-island-id="flaky"] .kxed-island-mount')).toBe('n=3')
    expect(await tab.textContent('#rest')).toBe('rest of page')
    expect((await tab.evaluate(() => window.__reported)).length).toBe(4)
  } finally {
    await opened.close()
  }
})

it('图表库一直没加载到时，ECharts 驱动报错', async () => {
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
    expect(await errorOf(opened.page, 'chart')).toBe('加载不了 chart')
  } finally {
    await opened.close()
  }
})
