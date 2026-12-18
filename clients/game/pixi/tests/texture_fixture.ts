import { BufferImageSource, Rectangle, Texture, type Sprite } from 'pixi.js'
import { expect } from 'vitest'
import type { AssetsBackendLike } from '../src/index.js'

export function createRealTexture(label: string, width = 16, height = 16): Texture {
  const source = new BufferImageSource({
    resource: new Uint8Array(width * height * 4).fill(255),
    width,
    height,
    label: `${label}:source`,
  })
  return new Texture({ source, label })
}

export interface SharedPackAssets {
  hero: Texture
  sheet: {
    textureSource: Texture['source']
    textures: Record<string, Texture>
    linkedSheets: unknown[]
    destroy(destroyBase?: boolean): void
  }
}

export function createRealTextureBundleBackend() {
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

export function assertSpriteRenderable(sprite: Sprite, expectedTexture: Texture): void {
  expect(sprite.destroyed).toBe(false)
  expect(sprite.texture).toBe(expectedTexture)
  expect(sprite.texture.destroyed).toBe(false)
  expect(sprite.texture.source).not.toBeNull()
  expect(sprite.texture.source.destroyed).toBe(false)
  expect(sprite.texture.source.resource).not.toBeNull()
  expect(sprite.texture.width).toBeGreaterThan(0)
  expect(sprite.texture.height).toBeGreaterThan(0)
}
