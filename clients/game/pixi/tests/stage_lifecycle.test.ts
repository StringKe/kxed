import {
  AnimatedSprite,
  BufferImageSource,
  Cache,
  Container,
  Rectangle,
  Sprite,
  Texture,
  type DestroyOptions,
} from 'pixi.js'
import { describe, expect, it } from 'vitest'
import {
  createMasterClock,
  type FrameCallback,
  type FrameScheduler,
} from '@kxed/game-core'
import {
  createAssetBundleManager,
  createPixiStageManager,
  type AssetsBackendLike,
  type GsapClockDriver,
  type PixiApplicationLike,
} from '../src/index.js'

class ManualScheduler implements FrameScheduler {
  private nowMs = 0
  private nextId = 1
  private callbacks = new Map<number, FrameCallback>()

  requestFrame(callback: FrameCallback): number {
    const id = this.nextId++
    this.callbacks.set(id, callback)
    return id
  }

  cancelFrame(handle: number): void {
    this.callbacks.delete(handle)
  }

  now(): number {
    return this.nowMs
  }

  step(deltaMs: number): void {
    this.nowMs += deltaMs
    const pending = Array.from(this.callbacks.entries())
    this.callbacks.clear()
    for (const [, cb] of pending) cb(this.nowMs)
  }
}

const noopGsapDriver: GsapClockDriver = {
  detachTicker: () => {},
  attachTicker: () => {},
  updateRoot: () => {},
}

function createRealTexture(label: string, width = 16, height = 16): Texture {
  const source = new BufferImageSource({
    resource: new Uint8Array(width * height * 4).fill(255),
    width,
    height,
    label: `${label}:source`,
  })
  return new Texture({ source, label })
}

interface DestroyCallRecord {
  rendererDestroyOptions?: boolean | { removeView?: boolean }
  options?: DestroyOptions
}

function createStageAppFixture(onRender?: (stage: Container) => void) {
  const stage = new Container()
  const destroyCalls: DestroyCallRecord[] = []
  let renderCount = 0

  const app: PixiApplicationLike = {
    stage,
    renderer: {
      resolution: 2,
      width: 720,
      height: 1280,
      resize(width, height, resolution) {
        this.width = width
        this.height = height
        if (resolution !== undefined) this.resolution = resolution
      },
    },
    async init() {},
    render() {
      renderCount += 1
      onRender?.(stage)
    },
    destroy(rendererDestroyOptions, options) {
      destroyCalls.push({ rendererDestroyOptions, options })
      if (!stage.destroyed) {
        stage.destroy(options)
      }
    },
  }

  return {
    app,
    stage,
    destroyCalls,
    getRenderCount: () => renderCount,
  }
}

interface SharedPackAssets {
  hero: Texture
  sheet: {
    textureSource: Texture['source']
    textures: Record<string, Texture>
    linkedSheets: unknown[]
    destroy(destroyBase?: boolean): void
  }
}

function createRealTextureBundleBackend() {
  const loadedPacks = new Map<string, SharedPackAssets>()
  const unloadedIds: string[] = []

  const backend: AssetsBackendLike = {
    async init() {},
    addBundle() {},
    async loadBundle<T>(bundleIds: string | string[]): Promise<T> {
      const id = Array.isArray(bundleIds) ? bundleIds[0]! : bundleIds
      let pack = loadedPacks.get(id)
      if (!pack) {
        const hero = createRealTexture(`${id}:hero`, 32, 32)
        const atlasBase = createRealTexture(`${id}:atlas`, 64, 64)
        const idle = new Texture({
          source: atlasBase.source,
          frame: new Rectangle(0, 0, 32, 32),
          label: `${id}:atlas:idle`,
        })
        const attack = new Texture({
          source: atlasBase.source,
          frame: new Rectangle(32, 0, 32, 32),
          label: `${id}:atlas:attack`,
        })
        pack = {
          hero,
          sheet: {
            textureSource: atlasBase.source,
            textures: { idle, attack },
            linkedSheets: [],
            destroy(destroyBase = false) {
              if (!idle.destroyed) idle.destroy(false)
              if (!attack.destroyed) attack.destroy(false)
              if (!atlasBase.destroyed) atlasBase.destroy(false)
              if (destroyBase && !atlasBase.source.destroyed) {
                atlasBase.source.destroy()
              }
            },
          },
        }
        loadedPacks.set(id, pack)
      }
      return pack as unknown as T
    },
    async backgroundLoadBundle() {},
    async unloadBundle(bundleIds: string | string[]) {
      const ids = Array.isArray(bundleIds) ? bundleIds : [bundleIds]
      for (const id of ids) {
        unloadedIds.push(id)
        const pack = loadedPacks.get(id)
        if (!pack) continue
        loadedPacks.delete(id)
        if (!pack.hero.destroyed) pack.hero.destroy(true)
        pack.sheet.destroy(true)
      }
    },
  }

  return { backend, unloadedIds }
}

function assertSpriteRenderable(sprite: Sprite, expectedTexture: Texture): void {
  expect(sprite.destroyed).toBe(false)
  expect(sprite.texture).toBe(expectedTexture)
  expect(sprite.texture.destroyed).toBe(false)
  expect(sprite.texture.source).not.toBeNull()
  expect(sprite.texture.source.destroyed).toBe(false)
  expect(sprite.texture.source.resource).not.toBeNull()
  expect(sprite.texture.width).toBeGreaterThan(0)
  expect(sprite.texture.height).toBeGreaterThan(0)
}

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
    const fixtureB = createStageAppFixture(() => {
      assertSpriteRenderable(spriteBHero, packB.hero)
      assertSpriteRenderable(spriteBAtlas, packB.sheet.textures.idle!)
      renderedValidTexturesInB += 1
    })

    const stageA = createPixiStageManager({ clock, app: fixtureA.app, gsapDriver: noopGsapDriver })
    const stageB = createPixiStageManager({ clock, app: fixtureB.app, gsapDriver: noopGsapDriver })
    await Promise.all([stageA.init(), stageB.init()])

    // 舞台 A 挂载共享纹理、图集帧、A 独占动态纹理、同底图动态子帧、复用动态纹理与离屏动态纹理
    const spriteAHero = new Sprite(packA.hero)
    const spriteAAtlas = new Sprite(packA.sheet.textures.idle)
    const dynamicTexA = createRealTexture('stage-a-dynamic', 24, 24)
    const dynamicSourceA = dynamicTexA.source
    const dynamicSpriteA = new Sprite(dynamicTexA)

    const subFrameFromSharedAtlas = new Texture({
      source: packA.sheet.textureSource,
      frame: new Rectangle(0, 0, 16, 16),
      label: 'stage-a-subframe',
    })
    const subFrameSpriteA = new Sprite(subFrameFromSharedAtlas)

    const dupDynamicTexA = createRealTexture('stage-a-dup-dynamic', 12, 12)
    const dupDynamicSourceA = dupDynamicTexA.source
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
    expect(fixtureA.destroyCalls).toHaveLength(1)
    expect(fixtureA.destroyCalls[0]).toEqual({
      rendererDestroyOptions: { removeView: true },
      options: { children: true, texture: false, textureSource: false },
    })

    // A 的子节点与独占动态纹理全部销毁
    expect(spriteAHero.destroyed).toBe(true)
    expect(dynamicSpriteA.destroyed).toBe(true)
    expect(dynamicTexA.destroyed).toBe(true)
    expect(dynamicSourceA.destroyed).toBe(true)
    expect(dupDynamicTexA.destroyed).toBe(true)
    expect(dupDynamicSourceA.destroyed).toBe(true)
    expect(offscreenTexA.destroyed).toBe(true)
    expect(offscreenSourceA.destroyed).toBe(true)
    // 动态子纹理销毁，但共享图集底图源完好
    expect(subFrameFromSharedAtlas.destroyed).toBe(true)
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

  it('先释放 scopeA 再销毁 stageA 时，只要 scopeB 仍持有引用，B 的共用纹理仍受保护', async () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    const { backend } = createRealTextureBundleBackend()
    const assets = createAssetBundleManager({ backend })

    const scopeA = assets.createScope('a-first')
    const scopeB = assets.createScope('b-alive')
    const packA = await scopeA.loadBundle<SharedPackAssets>('pack-reverse')
    const packB = await scopeB.loadBundle<SharedPackAssets>('pack-reverse')

    const fixtureA = createStageAppFixture()
    const fixtureB = createStageAppFixture()
    const stageA = createPixiStageManager({ clock, app: fixtureA.app, gsapDriver: noopGsapDriver })
    const stageB = createPixiStageManager({ clock, app: fixtureB.app, gsapDriver: noopGsapDriver })
    await Promise.all([stageA.init(), stageB.init()])

    const dynamicA = createRealTexture('reverse-dyn-a')
    fixtureA.stage.addChild(new Sprite(packA.hero), new Sprite(dynamicA))
    const spriteB = new Sprite(packB.hero)
    fixtureB.stage.addChild(spriteB)

    // 先 dispose scopeA，再 destroy stageA
    await scopeA.dispose()
    expect(assets.getRefCount('pack-reverse')).toBe(1)

    stageA.destroy()
    expect(dynamicA.destroyed).toBe(true)
    assertSpriteRenderable(spriteB, packB.hero)

    stageB.destroy()
    await scopeB.dispose()
    expect(packB.hero.destroyed).toBe(true)
    clock.dispose()
  })

  it('支持显式选择旧行为 texturePolicy="all"、完全保留 "none" 与 preserveTextures 额外保留', async () => {
    const scheduler = new ManualScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    const { backend } = createRealTextureBundleBackend()
    const assets = createAssetBundleManager({ backend })
    const scope = assets.createScope('legacy-check')
    const pack = await scope.loadBundle<SharedPackAssets>('pack-legacy')

    // 1. 显式选择旧行为：全部销毁（包括资源包共享纹理）
    const legacyFixture = createStageAppFixture()
    const legacyStage = createPixiStageManager({ clock, app: legacyFixture.app, gsapDriver: noopGsapDriver })
    await legacyStage.init()
    const legacyHeroSource = pack.hero.source
    legacyFixture.stage.addChild(new Sprite(pack.hero))

    legacyStage.destroy({ removeView: false, texturePolicy: 'all' })
    expect(legacyFixture.destroyCalls[0]).toEqual({
      rendererDestroyOptions: { removeView: false },
      options: { children: true, texture: true, textureSource: true },
    })
    expect(pack.hero.destroyed).toBe(true)
    expect(legacyHeroSource.destroyed).toBe(true)
    await scope.dispose()

    // 2. texturePolicy="none"：仅销毁子节点，不销毁动态纹理
    const noneFixture = createStageAppFixture()
    const noneStage = createPixiStageManager({
      clock,
      app: noneFixture.app,
      gsapDriver: noopGsapDriver,
      textureDestroyPolicy: 'none',
    })
    await noneStage.init()
    const keepDynamic = createRealTexture('keep-dynamic')
    const noneSprite = new Sprite(keepDynamic)
    noneFixture.stage.addChild(noneSprite)
    noneStage.destroy()
    expect(noneSprite.destroyed).toBe(true)
    expect(keepDynamic.destroyed).toBe(false)
    expect(keepDynamic.source.destroyed).toBe(false)
    keepDynamic.destroy(true)

    // 3. preserveTextures：默认 owned 策略下保护未经过 AssetBundleManager 的外部共享纹理
    const preserveFixture = createStageAppFixture()
    const preserveStage = createPixiStageManager({ clock, app: preserveFixture.app, gsapDriver: noopGsapDriver })
    await preserveStage.init()
    const externalShared = createRealTexture('external-shared')
    const localOwned = createRealTexture('local-owned')
    const localOwnedSource = localOwned.source
    preserveFixture.stage.addChild(new Sprite(externalShared), new Sprite(localOwned))

    preserveStage.destroy({ preserveTextures: [externalShared] })
    expect(externalShared.destroyed).toBe(false)
    expect(externalShared.source.destroyed).toBe(false)
    expect(localOwned.destroyed).toBe(true)
    expect(localOwnedSource.destroyed).toBe(true)
    externalShared.destroy(true)

    clock.dispose()
  })

  it('保护 Pixi 全局 Cache 纹理与内置单例，同时清理 AnimatedSprite 中的动态帧及异步竞态销毁', async () => {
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

      const initPromise = pendingStage.init()
      pendingStage.destroy({ removeView: false })
      releaseInit()
      await initPromise

      expect(pendingFixture.destroyCalls[0]).toEqual({
        rendererDestroyOptions: { removeView: false },
        options: { children: true, texture: false, textureSource: false },
      })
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
      uninitStage.ownTexture(cachedTex)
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
