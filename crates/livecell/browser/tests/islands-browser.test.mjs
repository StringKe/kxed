import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

function islandHtml(hash, payloadJson, extra = '') {
  return `<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="0">${extra}<div class="kxed-island" data-livecell-key="island:chart-1" data-livecell-island-id="chart-1" data-livecell-island-kind="echarts" data-livecell-island-hash="${hash}" data-livecell-island-events="[&quot;select_point&quot;,&quot;hide_chart&quot;]"><script type="application/json" data-livecell-island-payload="">${payloadJson}</script><div class="kxed-island-mount" data-livecell-key="island-mount:chart-1" data-livecell-ignore=""></div></div></main>`
}

test('real Chromium keeps JsIsland canvas alive across Alpine.morph updates and unmounts on removal under strict CSP', async () => {
  const initialBody = islandHtml('hash-v1', '{"values":[10,20],"safe":"\\u003c/script\\u003e"}')
  const updatedHtml = islandHtml('hash-v2', '{"values":[30,40,50],"safe":"ok"}', '<p id="banner">updated</p>')
  const removedHtml = '<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="2"><p id="gone">removed</p></main>'

  const opened = await openPage(browser, initialBody, {
    init: () => {
      window.WebSocket = undefined
    },
    files: {
      '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
    },
  })
  try {
    const { page } = opened
    const receivedCalls = []
    let revision = 0
    await page.route('http://kxed.test/_livecell', async (route) => {
      const request = route.request()
      if (request.method() === 'GET') {
        return route.fulfill({ contentType: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) })
      }
      const body = JSON.parse(request.postData() || '{}')
      receivedCalls.push(body.calls || [])
      const method = body.calls?.[0]?.method
      revision += 1
      const html = method === 'hide_chart' ? removedHtml : updatedHtml
      return route.fulfill({
        contentType: 'application/json',
        body: JSON.stringify({
          version: 1,
          page: 'page-a',
          event_id: body.event_id,
          revision,
          returns: [method],
          assets: [],
          effects: [{ kind: 'morph', target: 'page-a', html }],
        }),
      })
    })

    const mounted = await page.evaluate(() => {
      const state = { mounts: 0, updates: 0, unmounts: 0, lastPayload: null, ctx: null, canvasRef: null }
      window.__islandState = state
      window.$kxed.registerIsland('echarts', {
        mount(el, payload, ctx) {
          state.mounts += 1
          state.lastPayload = payload
          state.ctx = ctx
          el.setAttribute('data-echarts-init', 'yes')
          const canvas = document.createElement('canvas')
          canvas.dataset.instance = 'kept-canvas'
          el.appendChild(canvas)
          state.canvasRef = canvas
          return { canvas, id: ctx.id }
        },
        update(instance, payload, ctx) {
          state.updates += 1
          state.lastPayload = payload
          state.ctx = ctx
          instance.canvas.dataset.updated = String(state.updates)
        },
        unmount(instance) {
          state.unmounts += 1
          instance.disposed = true
        },
      })
      return { mounts: state.mounts, safe: state.lastPayload.safe, values: state.lastPayload.values }
    })
    assert.deepEqual(mounted, { mounts: 1, safe: '</script>', values: [10, 20] })

    await page.evaluate(() => window.__islandState.ctx.emit('select_point', { stage: 'Paid' }))
    await nextFrame(page)

    const afterUpdate = await page.evaluate(() => {
      const state = window.__islandState
      const mountEl = document.querySelector('.kxed-island-mount')
      const liveCanvas = mountEl?.querySelector('canvas')
      return {
        mounts: state.mounts,
        updates: state.updates,
        unmounts: state.unmounts,
        sameCanvasNode: liveCanvas === state.canvasRef,
        initAttrKept: mountEl?.getAttribute('data-echarts-init'),
        updatedAttr: liveCanvas?.dataset.updated,
        values: state.lastPayload.values,
        banner: document.getElementById('banner')?.textContent,
      }
    })
    assert.deepEqual(afterUpdate, {
      mounts: 1,
      updates: 1,
      unmounts: 0,
      sameCanvasNode: true,
      initAttrKept: 'yes',
      updatedAttr: '1',
      values: [30, 40, 50],
      banner: 'updated',
    })
    assert.deepEqual(receivedCalls[0], [{ method: 'select_point', params: [{ stage: 'Paid' }], metadata: { island: 'chart-1', kind: 'echarts' } }])

    await page.evaluate(() => window.__islandState.ctx.emit('hide_chart'))
    await nextFrame(page)

    const afterRemove = await page.evaluate(() => ({
      mounts: window.__islandState.mounts,
      updates: window.__islandState.updates,
      unmounts: window.__islandState.unmounts,
      gone: document.getElementById('gone')?.textContent,
    }))
    assert.deepEqual(afterRemove, { mounts: 1, updates: 1, unmounts: 1, gone: 'removed' })
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
