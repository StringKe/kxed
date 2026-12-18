import { Texture, type Container, type TextureSource } from 'pixi.js'

export interface PixiStageDestroyOptions {
  /** 是否从 DOM 移除渲染器画布，默认 true。 */
  removeView?: boolean
  /** 通过 `ownTexture` 登记过、但仍要留给其他使用方的纹理或纹理源。 */
  preserveTextures?: Iterable<Texture | TextureSource>
}

export interface DestroyableStageApp {
  readonly stage: Container
  destroy(
    rendererDestroyOptions?: boolean | { removeView?: boolean },
    options?: { children?: boolean; texture?: boolean; textureSource?: boolean },
  ): void
}

/** 只销毁调用过 `ownTexture` 的纹理；显示树和 Pixi 缓存里的其余纹理一律不碰，归属由调用方声明。 */
export function destroyOwnedTextures(
  ownedTextures: Iterable<Texture>,
  preserveTextures?: Iterable<Texture | TextureSource>,
): void {
  const keep = new Set<object>([Texture.EMPTY, Texture.WHITE, Texture.EMPTY.source, Texture.WHITE.source])
  for (const item of preserveTextures ?? []) keep.add(item)

  const sources = new Set<TextureSource>()
  for (const texture of new Set(ownedTextures)) {
    if (texture.destroyed || keep.has(texture)) continue
    const source = texture.source
    if (source && !source.destroyed && !keep.has(source)) sources.add(source)
    texture.destroy(false)
  }
  for (const source of sources) {
    if (!source.destroyed) source.destroy()
  }
}

/** 销毁 Pixi Application 和自有纹理；`app.destroy` 抛错时纹理仍会销毁，错误继续向上抛。 */
export function destroyStageApp(
  app: DestroyableStageApp,
  options: PixiStageDestroyOptions,
  ownedTextures: ReadonlySet<Texture>,
): void {
  try {
    app.destroy({ removeView: options.removeView ?? true }, { children: true, texture: false, textureSource: false })
  } finally {
    destroyOwnedTextures(ownedTextures, options.preserveTextures)
  }
}
