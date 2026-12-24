import { BufferImageSource, Container, Rectangle, Sprite, Texture } from 'pixi.js'
import { describe, expect, it } from 'vitest'
import { createMasterClock, type FrameScheduler } from '@kxed/game-core'
import {
  createPixiStageManager,
  type GsapClockDriver,
  type PixiApplicationLike,
} from '../src/index.js'

const idleScheduler: FrameScheduler = {
  requestFrame: () => 1,
  cancelFrame: () => {},
  now: () => 0,
}

const noopGsapDriver: GsapClockDriver = {
  detachTicker: () => {},
  attachTicker: () => {},
  updateRoot: () => {},
}

function createRealTexture(label: string, size = 16): Texture {
  const source = new BufferImageSource({
    resource: new Uint8Array(size * size * 4).fill(255),
    width: size,
    height: size,
    label: `${label}:source`,
  })
  return new Texture({ source, label })
}

function createStageAppFixture() {
  const stage = new Container()
  const app: PixiApplicationLike = {
    stage,
    renderer: { resolution: 1, width: 100, height: 100, resize() {} },
    async init() {},
    render() {},
    destroy(_rendererOptions, options) {
      if (!stage.destroyed) stage.destroy(options)
    },
  }
  return { app, stage }
}

function createClock() {
  return createMasterClock({ scheduler: idleScheduler, autoPauseOnHidden: false })
}

describe('PixiStageManager 自有纹理归属', () => {
  it('只销毁 ownTexture 登记的纹理：显示树上未登记的共享纹理不受影响，preserveTextures 可留住已登记的纹理', async () => {
    const clock = createClock()

    // 两个舞台共用一张运行时自建、不在资源包也不在 Pixi 缓存里的纹理：先销毁的舞台不能毁掉它
    const sharedRuntime = createRealTexture('shared-runtime')
    const fixtureA = createStageAppFixture()
    const fixtureB = createStageAppFixture()
    const stageA = createPixiStageManager({ clock, app: fixtureA.app, gsapDriver: noopGsapDriver })
    const stageB = createPixiStageManager({ clock, app: fixtureB.app, gsapDriver: noopGsapDriver })
    await Promise.all([stageA.init(), stageB.init()])
    fixtureA.stage.addChild(new Sprite(sharedRuntime))
    const spriteB = new Sprite(sharedRuntime)
    fixtureB.stage.addChild(spriteB)

    stageA.destroy()
    expect(spriteB.destroyed).toBe(false)
    expect(sharedRuntime.destroyed).toBe(false)
    expect(sharedRuntime.source.destroyed).toBe(false)
    stageB.destroy()
    expect(sharedRuntime.destroyed).toBe(false)
    expect(sharedRuntime.source.destroyed).toBe(false)
    sharedRuntime.destroy(true)

    // preserveTextures：已登记但要留给别处使用的纹理不销毁，其余登记的照常销毁
    const preserveFixture = createStageAppFixture()
    const preserveStage = createPixiStageManager({ clock, app: preserveFixture.app, gsapDriver: noopGsapDriver })
    await preserveStage.init()
    const kept = createRealTexture('kept')
    const localOwned = createRealTexture('local-owned')
    const localOwnedSource = localOwned.source
    preserveStage.ownTexture(kept)
    preserveStage.ownTexture(localOwned)

    preserveStage.destroy({ preserveTextures: [kept] })
    expect(kept.destroyed).toBe(false)
    expect(kept.source.destroyed).toBe(false)
    expect(localOwned.destroyed).toBe(true)
    expect(localOwnedSource.destroyed).toBe(true)
    kept.destroy(true)

    clock.dispose()
  })

  it('app.destroy 抛错时仍销毁自有纹理、释放 root，错误向上抛，重复 destroy 不再执行', async () => {
    const clock = createClock()
    const fixture = createStageAppFixture()
    fixture.app.destroy = () => {
      throw new Error('renderer destroy failed')
    }
    const stage = createPixiStageManager({ clock, app: fixture.app, gsapDriver: noopGsapDriver })
    await stage.init()
    const owned = createRealTexture('owned-on-throw')
    stage.ownTexture(owned)

    expect(() => stage.destroy()).toThrow('renderer destroy failed')
    expect(owned.destroyed).toBe(true)
    expect(owned.source.destroyed).toBe(true)
    expect(() => stage.destroy()).not.toThrow()

    clock.dispose()
  })

  it('keepSource 只销毁从共享图集切出的子帧，另一个舞台仍能用同一张底图', () => {
    const clock = createClock()
    const atlas = createRealTexture('shared-atlas')
    const cut = () => new Texture({ source: atlas.source, frame: new Rectangle(0, 0, 16, 16) })
    const [first, second] = [0, 1].map(() =>
      createPixiStageManager({ clock, app: createStageAppFixture().app, gsapDriver: noopGsapDriver }),
    )
    const [firstCut, secondCut, lateCut] = [cut(), cut(), cut()]
    first!.ownTexture(firstCut, { keepSource: true })
    second!.ownTexture(secondCut, { keepSource: true })
    first!.destroy()
    first!.ownTexture(lateCut, { keepSource: true })
    expect([firstCut.destroyed, lateCut.destroyed, secondCut.destroyed]).toEqual([true, true, false])
    expect(atlas.source.destroyed).toBe(false)
    second!.ownTexture(atlas)
    second!.destroy()
    expect([secondCut.destroyed, atlas.source.destroyed]).toEqual([true, true])
  })

  it('舞台销毁后再调 ownTexture 会立即销毁传入的纹理', async () => {
    const clock = createClock()
    const fixture = createStageAppFixture()
    const stage = createPixiStageManager({ clock, app: fixture.app, gsapDriver: noopGsapDriver })
    await stage.init()
    stage.destroy()

    const late = createRealTexture('late-render-texture')
    const release = stage.ownTexture(late)
    expect(late.destroyed).toBe(true)
    expect(late.source.destroyed).toBe(true)
    expect(() => release()).not.toThrow()

    clock.dispose()
  })
})
