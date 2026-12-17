import { Cache, Texture, type Container, type TextureSource } from 'pixi.js'
import {
  collectResourcesInto,
  isManagedByAssetBundle,
  isTextureLike,
} from './texture_registry.js'

export type StageTextureDestroyPolicy = 'owned' | 'all' | 'none'

export interface PixiStageDestroyOptions {
  /** 是否从 DOM 移除渲染器画布，默认 true。 */
  removeView?: boolean
  /** 纹理销毁策略：`'owned'` 仅销毁本舞台拥有的纹理（默认）；`'all'` 全部销毁（旧行为）；`'none'` 保留全部纹理。 */
  texturePolicy?: StageTextureDestroyPolicy
  /** 额外保留、不随本舞台销毁的纹理或纹理源。 */
  preserveTextures?: Iterable<Texture | TextureSource>
}

export interface ResolvedStageDestroyOptions {
  readonly removeView: boolean
  readonly texturePolicy: StageTextureDestroyPolicy
  readonly preserveTextures?: Iterable<Texture | TextureSource>
}

export interface DestroyableStageApp {
  readonly stage: Container
  destroy(
    rendererDestroyOptions?: boolean | { removeView?: boolean },
    options?: { children?: boolean; texture?: boolean; textureSource?: boolean },
  ): void
}

function collectProtectedResources(preserveTextures?: Iterable<Texture | TextureSource>): Set<object> {
  const protectedSet = new Set<object>()
  protectedSet.add(Texture.EMPTY)
  if (Texture.EMPTY.source) protectedSet.add(Texture.EMPTY.source)
  protectedSet.add(Texture.WHITE)
  if (Texture.WHITE.source) protectedSet.add(Texture.WHITE.source)

  const internalCache = (Cache as unknown as { _cache?: Map<string, unknown> })._cache
  if (internalCache instanceof Map) {
    const visited = new Set<object>()
    for (const entry of internalCache.values()) {
      collectResourcesInto(entry, protectedSet, visited)
    }
  }

  if (preserveTextures) {
    const visited = new Set<object>()
    for (const item of preserveTextures) {
      collectResourcesInto(item, protectedSet, visited)
    }
  }

  return protectedSet
}

function extractGraphicsTextures(node: unknown, out: Set<Texture>): void {
  const ownedContext = (node as { _ownedContext?: unknown })._ownedContext
  if (!ownedContext || typeof ownedContext !== 'object') return

  const ctx = ownedContext as {
    _fillStyle?: { texture?: unknown }
    _strokeStyle?: { texture?: unknown }
    instructions?: Array<{ data?: { fillStyle?: { texture?: unknown }; strokeStyle?: { texture?: unknown }; texture?: unknown } }>
  }
  if (isTextureLike(ctx._fillStyle?.texture)) out.add(ctx._fillStyle.texture)
  if (isTextureLike(ctx._strokeStyle?.texture)) out.add(ctx._strokeStyle.texture)
  if (Array.isArray(ctx.instructions)) {
    for (const inst of ctx.instructions) {
      const data = inst?.data
      if (!data) continue
      if (isTextureLike(data.texture)) out.add(data.texture)
      if (isTextureLike(data.fillStyle?.texture)) out.add(data.fillStyle.texture)
      if (isTextureLike(data.strokeStyle?.texture)) out.add(data.strokeStyle.texture)
    }
  }
}

function collectStageTextures(node: unknown, out: Set<Texture>, visited: Set<object>): void {
  if (typeof node !== 'object' || node === null) return
  if (visited.has(node)) return
  visited.add(node)

  const record = node as { texture?: unknown; textures?: unknown; children?: unknown }
  if (isTextureLike(record.texture)) {
    out.add(record.texture)
  }
  if (Array.isArray(record.textures)) {
    for (const item of record.textures) {
      if (isTextureLike(item)) {
        out.add(item)
      } else if (typeof item === 'object' && item !== null && isTextureLike((item as { texture?: unknown }).texture)) {
        out.add((item as { texture: Texture }).texture)
      }
    }
  }
  extractGraphicsTextures(node, out)

  if (Array.isArray(record.children)) {
    for (const child of record.children) {
      collectStageTextures(child, out, visited)
    }
  }
}

export function resolveStageDestroyOptions(
  options: boolean | PixiStageDestroyOptions | undefined,
  defaultPolicy: StageTextureDestroyPolicy,
): ResolvedStageDestroyOptions {
  if (typeof options === 'boolean') {
    return { removeView: options, texturePolicy: defaultPolicy }
  }
  return {
    removeView: options?.removeView ?? true,
    texturePolicy: options?.texturePolicy ?? defaultPolicy,
    preserveTextures: options?.preserveTextures,
  }
}

function collectOwnedTargets(
  candidates: Iterable<Texture>,
  preserveTextures?: Iterable<Texture | TextureSource>,
): { textures: Texture[]; sources: Set<TextureSource> } {
  const protectedSet = collectProtectedResources(preserveTextures)
  const isProtected = (resource: object) => protectedSet.has(resource) || isManagedByAssetBundle(resource)

  const uniqueCandidates = Array.from(new Set(candidates))
  for (const texture of uniqueCandidates) {
    if (isProtected(texture) && texture.source && typeof texture.source === 'object') {
      protectedSet.add(texture.source)
    }
  }

  const textures: Texture[] = []
  const sources = new Set<TextureSource>()
  for (const texture of uniqueCandidates) {
    if (texture.destroyed || isProtected(texture)) continue
    textures.push(texture)
    const source = texture.source
    if (source && !source.destroyed && !isProtected(source)) {
      sources.add(source)
    }
  }
  return { textures, sources }
}

export function destroyOwnedTexturesOnly(
  ownedTextures: Iterable<Texture>,
  options: ResolvedStageDestroyOptions,
): void {
  if (options.texturePolicy === 'none') return
  if (options.texturePolicy === 'all') {
    const sources = new Set<TextureSource>()
    for (const texture of ownedTextures) {
      if (texture.destroyed || texture === Texture.EMPTY || texture === Texture.WHITE) continue
      const source = texture.source
      if (source && !source.destroyed && source !== Texture.EMPTY.source && source !== Texture.WHITE.source) {
        sources.add(source)
      }
      texture.destroy(false)
    }
    for (const source of sources) {
      if (!source.destroyed) source.destroy()
    }
    return
  }
  const { textures, sources } = collectOwnedTargets(ownedTextures, options.preserveTextures)
  for (const texture of textures) {
    if (!texture.destroyed) texture.destroy(false)
  }
  for (const source of sources) {
    if (!source.destroyed) source.destroy()
  }
}

/** 按策略安全销毁 Pixi Application，默认仅销毁本舞台拥有的动态纹理并保留受外部托管的共享纹理。 */
export function destroyStageApp(
  app: DestroyableStageApp,
  options: ResolvedStageDestroyOptions,
  ownedTextures: ReadonlySet<Texture>,
): void {
  if (options.texturePolicy === 'all') {
    app.destroy({ removeView: options.removeView }, { children: true, texture: true, textureSource: true })
    destroyOwnedTexturesOnly(ownedTextures, options)
    return
  }

  if (options.texturePolicy === 'none') {
    app.destroy({ removeView: options.removeView }, { children: true, texture: false, textureSource: false })
    return
  }

  const candidates = new Set<Texture>(ownedTextures)
  collectStageTextures(app.stage, candidates, new Set())
  const { textures, sources } = collectOwnedTargets(candidates, options.preserveTextures)

  app.destroy({ removeView: options.removeView }, { children: true, texture: false, textureSource: false })

  for (const texture of textures) {
    if (!texture.destroyed) texture.destroy(false)
  }
  for (const source of sources) {
    if (!source.destroyed) source.destroy()
  }
}
