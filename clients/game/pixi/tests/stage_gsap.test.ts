import { Container } from 'pixi.js'
import { gsap } from 'gsap'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createMasterClock, type FrameScheduler } from '@kxed/game-core'
import { createPixiStageManager, type PixiApplicationLike } from '../src/index.js'

const idleScheduler: FrameScheduler = {
  requestFrame: () => 1,
  cancelFrame: () => {},
  now: () => 0,
}

function createApp(): PixiApplicationLike {
  return {
    stage: new Container(),
    renderer: { resolution: 1, width: 100, height: 100, resize() {} },
    async init() {},
    render() {},
    destroy() {},
  }
}

afterEach(() => {
  vi.restoreAllMocks()
})

describe('默认 GSAP 驱动的跨舞台计数', () => {
  it('多个舞台并存时只有最后一个销毁才恢复 GSAP ticker', async () => {
    const remove = vi.spyOn(gsap.ticker, 'remove')
    const add = vi.spyOn(gsap.ticker, 'add')
    const clock = createMasterClock({ scheduler: idleScheduler, autoPauseOnHidden: false })
    const a = createPixiStageManager({ clock, app: createApp() })
    const b = createPixiStageManager({ clock, app: createApp() })
    await Promise.all([a.init(), b.init()])
    expect(remove).toHaveBeenCalledTimes(1)

    a.destroy()
    expect(add).not.toHaveBeenCalled()
    b.destroy()
    expect(add).toHaveBeenCalledTimes(1)

    clock.dispose()
  })

  it('从未初始化的舞台销毁时不恢复 GSAP ticker', () => {
    const add = vi.spyOn(gsap.ticker, 'add')
    const clock = createMasterClock({ scheduler: idleScheduler, autoPauseOnHidden: false })
    const stage = createPixiStageManager({ clock, app: createApp() })
    stage.destroy()
    expect(add).not.toHaveBeenCalled()
    clock.dispose()
  })
})
