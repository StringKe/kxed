import assert from 'node:assert/strict'
import { Container } from 'pixi.js'
import { createViewportAdapter, designToScreen, screenToDesign } from '@kxed/game-pixi'

assert.equal(typeof window, 'undefined')
const portrait = { width: 360, height: 640 }
for (const orientationMode of ['portrait', 'landscape', 'auto']) {
  for (const fitMode of ['contain', 'cover']) {
    const adapter = createViewportAdapter({ portrait, orientationMode, fitMode, initialWidth: 360, initialHeight: 640 })
    const bound = new Container()
    const unbind = adapter.bindContainer(bound)
    for (const [width, height] of [[390, 844], [1280, 720], [375, 375], [844, 390], [360, 640]]) {
      for (const top of [0, 44]) {
        const left = top / 2
        const bottom = top ? 34 : 0
        const resized = adapter.resize(width, height, { top, left, bottom })
        const current = adapter.layout()
        assert.deepEqual(current, resized)
        assert.equal(current.screenWidth, width)
        assert.equal(current.screenHeight, height)
        const target = new Container()
        adapter.applyTo(target)
        for (const container of [bound, target]) {
          assert.equal(container.position.x, current.offsetX)
          assert.equal(container.position.y, current.offsetY)
          assert.equal(container.scale.x, current.scale)
          assert.equal(container.scale.y, current.scale)
        }
        for (const fraction of [0, 0.25, 0.5, 1]) {
          const x = current.designWidth * fraction
          const y = current.designHeight * fraction
          const point = designToScreen(current, x, y)
          assert.equal(point.x, target.position.x + x * target.scale.x)
          assert.equal(point.y, target.position.y + y * target.scale.y)
          if (fraction === 0.5) {
            assert.ok(Math.abs(point.x - (width + left) / 2) < 1e-6)
            assert.ok(Math.abs(point.y - (height + top - bottom) / 2) < 1e-6)
          }
          const back = screenToDesign(current, point.x, point.y)
          assert.ok(Math.abs(back.x - x) < 1e-6 && Math.abs(back.y - y) < 1e-6)
        }
      }
    }
    unbind()
    adapter.dispose()
  }
}
