import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { Container } from 'pixi.js'
import { describe, expect, it } from 'vitest'
import {
  DEFAULT_LANDSCAPE_RESOLUTION,
  DEFAULT_PORTRAIT_RESOLUTION,
  LAYER_NAMES,
  createLayerManager,
  createViewportAdapter,
  computeViewportLayout,
  designToScreen,
  screenToDesign,
} from '../src/index.js'

describe('ViewportAdapter', () => {
  it('纯 Node 中连续 resize 后布局、容器和屏幕反投影保持一致', () => {
    execFileSync(process.execPath, [fileURLToPath(new URL('./viewport_node.mjs', import.meta.url))], { stdio: 'pipe' })
  })

  it('自动识别竖屏与横屏设计分辨率并按安全区居中缩放', () => {
    const portrait = computeViewportLayout({
      screenWidth: 390,
      screenHeight: 844,
      safeArea: { top: 44, bottom: 34, left: 0, right: 0 },
    })
    expect(portrait.orientation).toBe('portrait')
    expect(portrait.designWidth).toBe(DEFAULT_PORTRAIT_RESOLUTION.width)
    expect(portrait.designHeight).toBe(DEFAULT_PORTRAIT_RESOLUTION.height)
    expect(portrait.safeWidth).toBe(390)
    expect(portrait.safeHeight).toBe(766)
    expect(portrait.scale).toBeCloseTo(Math.min(390 / 1080, 766 / 1920), 6)
    expect(portrait.offsetX).toBeCloseTo((390 - 1080 * portrait.scale) / 2, 6)
    expect(portrait.offsetY).toBeCloseTo(44 + (766 - 1920 * portrait.scale) / 2, 6)

    const landscape = computeViewportLayout({
      screenWidth: 1280,
      screenHeight: 720,
      safeArea: { left: 40, right: 40 },
    })
    expect(landscape.orientation).toBe('landscape')
    expect(landscape.designWidth).toBe(DEFAULT_LANDSCAPE_RESOLUTION.width)
    expect(landscape.designHeight).toBe(DEFAULT_LANDSCAPE_RESOLUTION.height)
    expect(landscape.scale).toBeCloseTo(1200 / 1920, 6)
    expect(landscape.offsetX).toBeCloseTo(40, 6)
    expect(landscape.offsetY).toBeCloseTo((720 - 1080 * landscape.scale) / 2, 6)
  })

  it('支持 cover 模式与屏幕/设计坐标双向无损转换', () => {
    const layout = computeViewportLayout({
      screenWidth: 1000,
      screenHeight: 1000,
      orientationMode: 'portrait',
      fitMode: 'cover',
    })
    expect(layout.scale).toBeCloseTo(1000 / 1080, 6)

    const screenPt = designToScreen(layout, 540, 960)
    expect(screenPt.x).toBeCloseTo(500, 6)
    expect(screenPt.y).toBeCloseTo(500, 6)

    const designPt = screenToDesign(layout, screenPt.x, screenPt.y)
    expect(designPt.x).toBeCloseTo(540, 6)
    expect(designPt.y).toBeCloseTo(960, 6)
  })

  it('响应 resize 自动同步绑定容器的位置与缩放', () => {
    const adapter = createViewportAdapter({ initialWidth: 1080, initialHeight: 1920 })
    const root = new Container()
    const unbind = adapter.bindContainer(root)

    expect(root.scale.x).toBeCloseTo(1, 6)
    expect(root.position.x).toBeCloseTo(0, 6)

    adapter.resize(540, 960)
    expect(root.scale.x).toBeCloseTo(0.5, 6)
    expect(root.scale.y).toBeCloseTo(0.5, 6)

    unbind()
    adapter.resize(1920, 1080)
    expect(root.scale.x).toBeCloseTo(0.5, 6)
    adapter.dispose()
  })

  it('固定竖版 360x640 启动并 resize 后，layout、applyTo 与屏幕反投影三者保持一致', () => {
    const adapter = createViewportAdapter({
      portrait: { width: 360, height: 640 },
      orientationMode: 'portrait',
      initialWidth: 360,
      initialHeight: 640,
    })
    const resized = adapter.resize(390, 844)
    const current = adapter.layout()
    expect(current).toEqual(resized)
    expect(current.screenWidth).toBe(390)
    expect(current.screenHeight).toBe(844)

    const target = new Container()
    adapter.applyTo(target)
    expect(target.position.x).toBeCloseTo(resized.offsetX, 6)
    expect(target.position.y).toBeCloseTo(resized.offsetY, 6)
    expect(target.scale.x).toBeCloseTo(resized.scale, 6)
    expect(target.scale.y).toBeCloseTo(resized.scale, 6)

    const designPt = { x: 180, y: 320 }
    const screenPt = designToScreen(current, designPt.x, designPt.y)
    expect(screenPt.x).toBeCloseTo(target.position.x + designPt.x * target.scale.x, 6)
    expect(screenPt.y).toBeCloseTo(target.position.y + designPt.y * target.scale.y, 6)

    const back = screenToDesign(current, screenPt.x, screenPt.y)
    expect(back.x).toBeCloseTo(designPt.x, 6)
    expect(back.y).toBeCloseTo(designPt.y, 6)

    adapter.dispose()
  })
})

describe('LayerManager', () => {
  it('按固定层级顺序初始化并禁用 sortableChildren', () => {
    const manager = createLayerManager()
    expect(manager.root.sortableChildren).toBe(false)
    expect(manager.root.children.map((c) => c.label)).toEqual([...LAYER_NAMES])
    for (const name of LAYER_NAMES) {
      expect(manager.get(name).sortableChildren).toBe(false)
    }
    manager.destroy()
  })

  it('支持按层挂载、移除、清空、显隐控制与销毁', () => {
    const externalRoot = new Container()
    const manager = createLayerManager({ root: externalRoot, ownsRoot: false })
    const sprite = new Container()
    const modal = new Container()

    manager.add('board', sprite)
    manager.add('modal', modal)
    expect(manager.get('board').children).toContain(sprite)
    expect(manager.get('modal').children).toContain(modal)

    manager.setVisible('modal', false)
    expect(manager.get('modal').visible).toBe(false)

    manager.remove('board', sprite)
    expect(manager.get('board').children).toHaveLength(0)

    manager.clearAll(true)
    expect(manager.get('modal').children).toHaveLength(0)
    expect(modal.destroyed).toBe(true)

    manager.destroy()
    expect(externalRoot.destroyed).toBe(false)
    expect(externalRoot.children).toHaveLength(0)
  })
})
