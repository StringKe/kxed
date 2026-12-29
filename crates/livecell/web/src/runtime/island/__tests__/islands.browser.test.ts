import type { Browser } from 'playwright-core'
import type { KxedIslandContext } from '#runtime/behavior/contract'
import type { WireMessage } from '#runtime/protocol/index'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'

interface ChartPayload {
  values: number[]
  safe: string
}

interface IslandState {
  mounts: number
  updates: number
  unmounts: number
  lastPayload: ChartPayload | null
  ctx: KxedIslandContext | null
  canvasRef: HTMLCanvasElement | null
}

type ProbeWindow = Window & typeof globalThis & { __islandState: IslandState }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

function islandHtml(hash: string, payloadJson: string, extra = '') {
  return `<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="0">${extra}<div class="kxed-island" data-livecell-key="island:chart-1" data-livecell-island-id="chart-1" data-livecell-island-kind="echarts" data-livecell-island-hash="${hash}" data-livecell-island-events="[&quot;select_point&quot;,&quot;hide_chart&quot;]"><script type="application/json" data-livecell-island-payload="">${payloadJson}</script><div class="kxed-island-mount" data-livecell-key="island-mount:chart-1" data-livecell-ignore=""></div></div></main>`
}

it('真实 Chromium 在严格 CSP 下，Alpine.morph 更新时保活 JsIsland 的 canvas，节点移除时卸载', async () => {
  const initialBody = islandHtml('hash-v1', '{"values":[10,20],"safe":"\\u003c/script\\u003e"}')
  const updatedHtml = islandHtml('hash-v2', '{"values":[30,40,50],"safe":"ok"}', '<p id="banner">updated</p>')
  const removedHtml = '<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="2"><p id="gone">removed</p></main>'

  const opened = await openPage(browser, initialBody, {
    init: () => {
      Reflect.set(window, 'WebSocket', undefined)
    },
    files: {
      '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
    },
  })
  try {
    const { page } = opened
    const receivedCalls: unknown[] = []
    let revision = 0
    await page.route('http://kxed.test/_livecell', async (route) => {
      const request = route.request()
      if (request.method() === 'GET') {
        return route.fulfill({ contentType: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) })
      }
      const body: Partial<WireMessage> = JSON.parse(request.postData() ?? '{}')
      receivedCalls.push(body.calls ?? [])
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
      const state: IslandState = { mounts: 0, updates: 0, unmounts: 0, lastPayload: null, ctx: null, canvasRef: null }
      ;(window as ProbeWindow).__islandState = state
      window.$kxed.registerIsland('echarts', {
        mount(el, payload: ChartPayload, ctx) {
          state.mounts += 1
          state.lastPayload = payload
          state.ctx = ctx
          el.setAttribute('data-echarts-init', 'yes')
          const canvas = document.createElement('canvas')
          canvas.dataset.instance = 'kept-canvas'
          el.appendChild(canvas)
          state.canvasRef = canvas
          return { canvas, id: ctx.id, disposed: false }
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
      const payload = window.defined<ChartPayload | null>(state.lastPayload, '挂载参数')
      return { mounts: state.mounts, safe: payload.safe, values: payload.values }
    })
    expect(mounted).toStrictEqual({ mounts: 1, safe: '</script>', values: [10, 20] })

    await page.evaluate(() => window.defined((window as ProbeWindow).__islandState.ctx).emit('select_point', { stage: 'Paid' }))
    await nextFrame(page)

    const afterUpdate = await page.evaluate(() => {
      const state = (window as ProbeWindow).__islandState
      const mountEl = document.querySelector('.kxed-island-mount')
      const liveCanvas = mountEl?.querySelector('canvas')
      return {
        mounts: state.mounts,
        updates: state.updates,
        unmounts: state.unmounts,
        sameCanvasNode: liveCanvas === state.canvasRef,
        initAttrKept: mountEl?.getAttribute('data-echarts-init'),
        updatedAttr: liveCanvas?.dataset.updated,
        values: state.lastPayload?.values,
        banner: document.getElementById('banner')?.textContent,
      }
    })
    expect(afterUpdate).toStrictEqual({
      mounts: 1,
      updates: 1,
      unmounts: 0,
      sameCanvasNode: true,
      initAttrKept: 'yes',
      updatedAttr: '1',
      values: [30, 40, 50],
      banner: 'updated',
    })
    expect(receivedCalls[0]).toStrictEqual([{ method: 'select_point', params: [{ stage: 'Paid' }], metadata: { island: 'chart-1', kind: 'echarts' } }])

    await page.evaluate(() => window.defined((window as ProbeWindow).__islandState.ctx).emit('hide_chart'))
    await nextFrame(page)

    const afterRemove = await page.evaluate(() => ({
      mounts: (window as ProbeWindow).__islandState.mounts,
      updates: (window as ProbeWindow).__islandState.updates,
      unmounts: (window as ProbeWindow).__islandState.unmounts,
      gone: document.getElementById('gone')?.textContent,
    }))
    expect(afterRemove).toStrictEqual({ mounts: 1, updates: 1, unmounts: 1, gone: 'removed' })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
