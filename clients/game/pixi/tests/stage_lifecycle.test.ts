import { AnimatedSprite, Cache, Rectangle, Sprite, Texture } from 'pixi.js'
import { describe, expect, it } from 'vitest'
import { createMasterClock } from '@kxed/game-core'
import { ManualScheduler } from '../../tests/frame_scheduler.js'
import { createAssetBundleManager, createPixiStageManager } from '../src/index.js'
import { createStageAppFixture, noopGsapDriver } from './stage_fixture.js'
import {
  assertSpriteRenderable,
  createRealTexture,
  createRealTextureBundleBackend,
  type SharedPackAssets,
} from './texture_fixture.js'

describe('PixiStageManager 跨舞台纹理生命周期与安全销毁', () => {
  it('A/B 共用同一 AssetBundleManager 资源包：A 销毁后 B 仍正常渲染，A 独占动态纹理随 A 销毁，B 释放后才真正卸载', async () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    const { backend, unloadedIds } = createRealTextureBundleBackend()
    const assets = createAssetBundleManager({ backend })

    const scopeA = assets.createScope('stage-a')
    const scopeB = assets.createScope('stage-b')
    const packA = await scopeA.loadBundle<SharedPackAssets>('shared-pack')
    const packB = await scopeB.loadBundle<SharedPackAssets>('shared-pack')
    expect(packA.hero).toBe(packB.hero)
    expect(assets.getRefCount('shared-pack')).toBe(2)

    const fixtureA = createStageAppFixture()
    let renderedValidTexturesInB = 0
    let spriteBHero!: Sprite
    let spriteBAtlas!: Sprite
    const fixtureB = createStageAppFixture({ onRender: () => {
      assertSpriteRenderable(spriteBHero, packB.hero)
      assertSpriteRenderable(spriteBAtlas, packB.sheet.textures.idle!)
      renderedValidTexturesInB += 1
    } })

    const stageA = createPixiStageManager({ clock, app: fixtureA.app, gsapDriver: noopGsapDriver })
    const stageB = createPixiStageManager({ clock, app: fixtureB.app, gsapDriver: noopGsapDriver })
    await Promise.all([stageA.init(), stageB.init()])

    // 舞台 A 挂载共享纹理、图集帧、A 独占动态纹理、同底图动态子帧、复用动态纹理与离屏动态纹理
    const spriteAHero = new Sprite(packA.hero)
    const spriteAAtlas = new Sprite(packA.sheet.textures.idle)
    const dynamicTexA = createRealTexture('stage-a-dynamic', 24, 24)
    const dynamicSourceA = dynamicTexA.source
    const dynamicSpriteA = new Sprite(dynamicTexA)
    stageA.ownTexture(dynamicTexA)

    const subFrameFromSharedAtlas = new Texture({
      source: packA.sheet.textureSource,
      frame: new Rectangle(0, 0, 16, 16),
      label: 'stage-a-subframe',
    })
    const subFrameSpriteA = new Sprite(subFrameFromSharedAtlas)

    const dupDynamicTexA = createRealTexture('stage-a-dup-dynamic', 12, 12)
    const dupDynamicSourceA = dupDynamicTexA.source
    stageA.ownTexture(dupDynamicTexA)
    stageA.ownTexture(dupDynamicTexA)
    const dupSprite1 = new Sprite(dupDynamicTexA)
    const dupSprite2 = new Sprite(dupDynamicTexA)

    const offscreenTexA = createRealTexture('stage-a-offscreen', 8, 8)
    const offscreenSourceA = offscreenTexA.source
    stageA.ownTexture(offscreenTexA)

    fixtureA.stage.addChild(
      spriteAHero,
      spriteAAtlas,
      dynamicSpriteA,
      subFrameSpriteA,
      dupSprite1,
      dupSprite2,
    )

    // 舞台 B 使用同一资源包中的共享纹理与图集帧
    spriteBHero = new Sprite(packB.hero)
    spriteBAtlas = new Sprite(packB.sheet.textures.idle)
    fixtureB.stage.addChild(spriteBHero, spriteBAtlas)

    // 1. 销毁舞台 A 并释放 scopeA
    stageA.destroy()

    // A 的子节点与登记过的独占纹理全部销毁
    expect(spriteAHero.destroyed).toBe(true)
    expect(dynamicSpriteA.destroyed).toBe(true)
    expect(dynamicTexA.destroyed).toBe(true)
    expect(dynamicSourceA.destroyed).toBe(true)
    expect(dupDynamicTexA.destroyed).toBe(true)
    expect(dupDynamicSourceA.destroyed).toBe(true)
    expect(offscreenTexA.destroyed).toBe(true)
    expect(offscreenSourceA.destroyed).toBe(true)
    // 没登记的子帧纹理不归本舞台，共享图集底图源完好
    expect(subFrameFromSharedAtlas.destroyed).toBe(false)
    expect(packA.sheet.textureSource.destroyed).toBe(false)

    // 共享纹理仍完好，scopeA 释放后引用计数降为 1 仍不卸载
    await scopeA.dispose()
    expect(assets.getRefCount('shared-pack')).toBe(1)
    expect(assets.isLoaded('shared-pack')).toBe(true)
    expect(unloadedIds).toEqual([])

    // 2. 舞台 B 经主时钟与 renderNow 均能正常渲染共享纹理
    clock.start()
    scheduler.step(0)
    scheduler.step(16)
    stageB.renderNow()
    expect(renderedValidTexturesInB).toBe(2)
    expect(fixtureB.getRenderCount()).toBe(2)

    // 3. 销毁舞台 B：scopeB 释放前资源包仍未被销毁，释放后才真正卸载纹理与底图源
    const sharedHeroSource = packB.hero.source
    const sharedAtlasSource = packB.sheet.textureSource
    stageB.destroy()
    expect(packB.hero.destroyed).toBe(false)
    expect(sharedHeroSource.destroyed).toBe(false)
    expect(packB.sheet.textures.idle!.destroyed).toBe(false)
    expect(sharedAtlasSource.destroyed).toBe(false)
    expect(unloadedIds).toEqual([])

    await scopeB.dispose()
    expect(assets.getRefCount('shared-pack')).toBe(0)
    expect(assets.isLoaded('shared-pack')).toBe(false)
    expect(unloadedIds).toEqual(['shared-pack'])
    expect(packB.hero.destroyed).toBe(true)
    expect(sharedHeroSource.destroyed).toBe(true)
    expect(packB.sheet.textures.idle!.destroyed).toBe(true)
    expect(sharedAtlasSource.destroyed).toBe(true)

    clock.dispose()
  })

  it('先释放 scope 或先销毁舞台，仍持有资源包的每个舞台都能继续渲染', async () => {
    const clock = createMasterClock({ scheduler: new ManualScheduler(), autoPauseOnHidden: false })
    for (let count = 2; count <= 5; count++) {
      for (let mask = 0; mask < 1 << (count - 1); mask++) {
        const { backend, unloadedIds } = createRealTextureBundleBackend()
        const assets = createAssetBundleManager({ backend })
        const owners = await Promise.all(Array.from({ length: count }, async (_, i) => {
          const scope = assets.createScope(i === 0 ? 'a-first' : `b-alive-${i}`)
          const pack = await scope.loadBundle<SharedPackAssets>('pack-reverse')
          const hero = new Sprite(pack.hero)
          const frame = new Sprite(pack.sheet.textures.idle)
          const dynamic = createRealTexture(`reverse-dyn-${i}`)
          const fixture = createStageAppFixture({ onRender() {
            assertSpriteRenderable(hero, pack.hero)
            assertSpriteRenderable(frame, pack.sheet.textures.idle!)
          } })
          const stage = createPixiStageManager({ clock, app: fixture.app, gsapDriver: noopGsapDriver })
          await stage.init()
          stage.ownTexture(dynamic)
          const borrowed = createRealTexture(`borrowed-${i}`)
          stage.stage.addChild(hero, frame, new Sprite(dynamic), new Sprite(borrowed))
          return { scope, pack, stage, fixture, dynamic, borrowed }
        }))
        const shared = owners[0]!.pack
        expect(assets.getRefCount('pack-reverse')).toBe(count)
        while (owners.length) {
          const [owner] = owners.splice(mask % owners.length, 1)
          const { scope, pack, stage, fixture, dynamic, borrowed } = owner!
          expect(pack.hero).toBe(shared.hero)
          const scopeFirst = owners.length > 0 && (mask & (1 << (owners.length - 1))) === 0
          if (scopeFirst) await scope.dispose()
          expect(assets.getRefCount('pack-reverse')).toBe(owners.length + (scopeFirst ? 0 : 1))
          stage.destroy()
          stage.destroy()
          expect(fixture.destroyCalls).toHaveLength(1)
          expect(dynamic.destroyed).toBe(true)
          expect(borrowed.destroyed).toBe(false)
          borrowed.destroy(true)
          expect(shared.hero.destroyed).toBe(false)
          expect(shared.sheet.textureSource.destroyed).toBe(false)
          if (!scopeFirst) await scope.dispose()
          expect(assets.getRefCount('pack-reverse')).toBe(owners.length)
          expect(unloadedIds).toEqual(owners.length ? [] : ['pack-reverse'])
          for (const survivor of owners) {
            survivor.stage.renderNow()
            expect(survivor.fixture.getRenderCount()).toBe(count - owners.length)
          }
        }
        expect(shared.hero.destroyed).toBe(true)
        expect(shared.sheet.textureSource.destroyed).toBe(true)
      }
    }
    clock.dispose()
  })

  it('不销毁 Pixi 全局 Cache 纹理与内置单例，销毁已登记的动态帧，并覆盖异步竞态销毁', async () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    const cachedKey = '__kxed_test_cached_texture__'
    const cachedTex = createRealTexture('pixi-cache-tex')
    Cache.set(cachedKey, cachedTex)

    try {
      const fixture = createStageAppFixture()
      const stage = createPixiStageManager({ clock, app: fixture.app, gsapDriver: noopGsapDriver })
      await stage.init()

      const animDynFrame = createRealTexture('anim-dyn-frame')
      const animDynSource = animDynFrame.source
      stage.ownTexture(animDynFrame)
      const anim = new AnimatedSprite([cachedTex, animDynFrame])
      const emptySprite = new Sprite(Texture.EMPTY)
      const whiteSprite = new Sprite(Texture.WHITE)
      fixture.stage.addChild(anim, emptySprite, whiteSprite)

      stage.destroy()
      expect(cachedTex.destroyed).toBe(false)
      expect(cachedTex.source.destroyed).toBe(false)
      expect(Texture.EMPTY.destroyed).toBe(false)
      expect(Texture.WHITE.destroyed).toBe(false)
      expect(animDynFrame.destroyed).toBe(true)
      expect(animDynSource.destroyed).toBe(true)

      // 异步 init 未完成时 destroy：遵循传入的 removeView 与默认安全策略
      let releaseInit!: () => void
      const pendingFixture = createStageAppFixture()
      pendingFixture.app.init = () =>
        new Promise<void>((resolve) => {
          releaseInit = resolve
        })
      const pendingStage = createPixiStageManager({
        clock,
        app: pendingFixture.app,
        gsapDriver: noopGsapDriver,
      })
      const pendingOwned = createRealTexture('pending-owned')
      const pendingOwnedSource = pendingOwned.source
      pendingFixture.stage.addChild(new Sprite(cachedTex), new Sprite(pendingOwned))
      pendingStage.ownTexture(pendingOwned)

      const initPromise = pendingStage.init()
      pendingStage.destroy({ removeView: false })
      releaseInit()
      await initPromise

      expect(cachedTex.destroyed).toBe(false)
      expect(pendingOwned.destroyed).toBe(true)
      expect(pendingOwnedSource.destroyed).toBe(true)

      // 未调用 init() 直接 destroy() 时，ownTexture 登记的动态纹理同样释放且不影响受保护纹理
      const uninitFixture = createStageAppFixture()
      const uninitStage = createPixiStageManager({
        clock,
        app: uninitFixture.app,
        gsapDriver: noopGsapDriver,
      })
      const uninitOwned = createRealTexture('uninit-owned')
      const uninitOwnedSource = uninitOwned.source
      uninitStage.ownTexture(uninitOwned)
      uninitStage.destroy()
      expect(uninitOwned.destroyed).toBe(true)
      expect(uninitOwnedSource.destroyed).toBe(true)
      expect(cachedTex.destroyed).toBe(false)
    } finally {
      Cache.remove(cachedKey)
      cachedTex.destroy(true)
      clock.dispose()
    }
  })
})
