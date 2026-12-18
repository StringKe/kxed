import assert from 'node:assert/strict'

const { Application, Graphics, DOMAdapter } = await import('pixi.js')
if (process.argv.includes('--without-stage')) {
  assert.throws(() => new Function('return 1'), EvalError)
  const app = new Application()
  await assert.rejects(
    app.init({ preference: 'canvas', width: 64, height: 64, autoStart: false, sharedTicker: false }),
    /unsafe-eval/,
  )
  process.exit(0)
}

const drawCalls = []
function createFakeContext2D() {
  return new Proxy({
    globalAlpha: 1,
    globalCompositeOperation: 'source-over',
    fillStyle: '#000',
    strokeStyle: '#000',
    imageSmoothingEnabled: true,
  }, {
    get(target, prop) {
      if (prop in target) return target[prop]
      return () => { drawCalls.push(String(prop)) }
    },
  })
}
globalThis.HTMLCanvasElement = class {
  style = {}
  context = createFakeContext2D()
  getContext(type) { return type === '2d' ? this.context : null }
  addEventListener() {}
  removeEventListener() {}
}
function createFakeCanvas(width = 64, height = 64) {
  return Object.assign(new HTMLCanvasElement(), { width, height })
}
globalThis.requestAnimationFrame = () => 1
globalThis.cancelAnimationFrame = () => {}
globalThis.addEventListener = () => {}
globalThis.removeEventListener = () => {}
globalThis.document = {
  body: { contains: (element) => element instanceof HTMLCanvasElement },
  createElement(tag) {
    if (tag === 'canvas') return createFakeCanvas(64, 64)
    return { style: {}, appendChild() {}, removeChild() {}, remove() {}, setAttribute() {} }
  },
  addEventListener() {},
  removeEventListener() {},
}

const { createPixiStageManager } = await import('@kxed/game-pixi')
const { createMasterClock } = await import('@kxed/game-core')
DOMAdapter.set({
  ...DOMAdapter.get(),
  createCanvas: createFakeCanvas,
  getCanvasRenderingContext2D() { return function FakeContext2D() {} },
  getWebGLRenderingContext() { return function FakeWebGL() {} },
})

function assertDrawn() {
  for (const call of ['clearRect', 'beginPath', 'rect', 'fill']) {
    assert.ok(drawCalls.includes(call), `缺少 Canvas 指令 ${call}`)
  }
  drawCalls.length = 0
}

const app = new Application()
await assert.doesNotReject(app.init({
  preference: 'canvas', canvas: createFakeCanvas(128, 128), width: 128, height: 128,
  autoStart: false, sharedTicker: false, backgroundColor: 0x112233,
}))
app.stage.addChild(new Graphics().rect(8, 8, 32, 32).fill(0xff0000))
app.render()
assert.ok(app.renderer.tick >= 1)
assertDrawn()
app.destroy(true, { children: true, texture: true, textureSource: true })

for (const [width, height, devicePixelRatio] of [
  [128, 128, 1], [390, 844, 3], [1280, 720, 1.75], [1080, 1920, 2], [375, 813, 3], [390, 844, 1.25],
]) {
  const clock = createMasterClock({
    scheduler: { requestFrame: () => 1, cancelFrame() {}, now: () => 0 },
    autoPauseOnHidden: false,
  })
  const stage = createPixiStageManager({
    clock, devicePixelRatio,
    gsapDriver: { detachTicker() {}, attachTicker() {}, updateRoot() {} },
  })
  const canvas = createFakeCanvas(width, height)
  await stage.init({ preference: 'canvas', canvas, width, height, backgroundColor: 0x223344 })
  assert.equal(stage.rendererBackend(), 'canvas')
  assert.equal(stage.initialized(), true)
  stage.stage.addChild(new Graphics().rect(4, 4, 24, 24).fill(0x00ff00))
  for (const tier of ['high', 'medium', 'low', 'high']) {
    clock.setQualityTier(tier)
    stage.renderNow()
    assertDrawn()
    const resolution = stage.resolution()
    assert.equal(canvas.width, Math.round(width * resolution))
    assert.equal(canvas.height, Math.round(height * resolution))
    assert.equal(stage.application.renderer.width, canvas.width / resolution)
    assert.equal(stage.application.renderer.height, canvas.height / resolution)
  }
  stage.destroy()
  clock.dispose()
}
