import { Container, type ApplicationOptions, type DestroyOptions } from 'pixi.js'
import type { GsapClockDriver, PixiApplicationLike } from '../src/index.js'

export const noopGsapDriver: GsapClockDriver = {
  detachTicker() {},
  attachTicker() {},
  updateRoot() {},
}

interface StageFixtureOptions {
  events?: string[]
  failBackends?: ReadonlySet<string>
  size?: { width: number; height: number; resolution: number }
  onRender?: () => void
}

export function createStageAppFixture({
  events,
  failBackends,
  size = { width: 720, height: 1280, resolution: 2 },
  onRender,
}: StageFixtureOptions = {}) {
  const stage = new Container()
  const initCalls: Array<Partial<ApplicationOptions> | undefined> = []
  const resizeCalls: Array<{ width: number; height: number; resolution?: number }> = []
  const destroyCalls: Array<{
    rendererDestroyOptions?: boolean | { removeView?: boolean }
    options?: DestroyOptions
  }> = []
  let renderCount = 0
  const app: PixiApplicationLike = {
    stage,
    renderer: {
      ...size,
      resize(width, height, resolution) {
        resizeCalls.push({ width, height, resolution })
        this.width = width
        this.height = height
        if (resolution !== undefined) this.resolution = resolution
      },
    },
    async init(options) {
      initCalls.push(options)
      if (typeof options?.preference === 'string' && failBackends?.has(options.preference)) {
        throw new Error(`${options.preference} adapter unavailable`)
      }
      if (options?.resolution !== undefined) this.renderer.resolution = options.resolution
    },
    render() {
      renderCount += 1
      events?.push('render')
      onRender?.()
    },
    destroy(rendererDestroyOptions, options) {
      events?.push('app.destroy')
      destroyCalls.push({ rendererDestroyOptions, options })
      if (!stage.destroyed) stage.destroy(options)
    },
  }
  return { app, stage, initCalls, resizeCalls, destroyCalls, getRenderCount: () => renderCount }
}
