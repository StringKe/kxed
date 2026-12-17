import { Texture, TextureSource } from 'pixi.js'

const managedResourceCounts = new WeakMap<object, number>()

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== 'object' || value === null) return false
  const proto = Object.getPrototypeOf(value)
  return proto === Object.prototype || proto === null
}

export function isTextureLike(value: unknown): value is Texture {
  if (value instanceof Texture) return true
  if (typeof value !== 'object' || value === null) return false
  const candidate = value as { isTexture?: unknown; destroy?: unknown }
  return candidate.isTexture === true && typeof candidate.destroy === 'function'
}

export function isTextureSourceLike(value: unknown): value is TextureSource {
  if (value instanceof TextureSource) return true
  if (typeof value !== 'object' || value === null) return false
  const candidate = value as { destroy?: unknown; uploadMethodId?: unknown; _gpuData?: unknown }
  return (
    typeof candidate.destroy === 'function' &&
    ('uploadMethodId' in candidate || '_gpuData' in candidate)
  )
}

function isDisplayObjectLike(value: object): boolean {
  return 'children' in value && 'parent' in value && 'renderGroup' in value
}

function isSpritesheetLike(value: object): value is {
  textureSource?: unknown
  textures?: Record<string, unknown>
  linkedSheets?: unknown[]
} {
  return (
    'textures' in value &&
    typeof (value as { textures?: unknown }).textures === 'object' &&
    (value as { textures?: unknown }).textures !== null &&
    ('textureSource' in value || 'linkedSheets' in value)
  )
}

export function collectResourcesInto(value: unknown, out: Set<object>, visited: Set<object>): void {
  if (typeof value !== 'object' || value === null) return
  if (visited.has(value)) return
  visited.add(value)

  if (isTextureLike(value)) {
    out.add(value)
    if (value.source && typeof value.source === 'object') {
      out.add(value.source)
    }
    return
  }

  if (isTextureSourceLike(value)) {
    out.add(value)
    return
  }

  if (isSpritesheetLike(value)) {
    if (value.textureSource) collectResourcesInto(value.textureSource, out, visited)
    if (value.textures) {
      for (const tex of Object.values(value.textures)) {
        collectResourcesInto(tex, out, visited)
      }
    }
    if (Array.isArray(value.linkedSheets)) {
      for (const sheet of value.linkedSheets) {
        collectResourcesInto(sheet, out, visited)
      }
    }
    return
  }

  if (Array.isArray(value)) {
    for (const item of value) collectResourcesInto(item, out, visited)
    return
  }

  if (value instanceof Set) {
    for (const item of value) collectResourcesInto(item, out, visited)
    return
  }

  if (value instanceof Map) {
    for (const item of value.values()) collectResourcesInto(item, out, visited)
    return
  }

  if (isDisplayObjectLike(value)) return

  if (isPlainRecord(value)) {
    for (const item of Object.values(value)) {
      collectResourcesInto(item, out, visited)
    }
  }
}

/** 登记由 AssetBundleManager 加载的资源包内全部纹理与纹理源，防止被单一舞台误销毁。 */
export function registerManagedBundleResources(payload: unknown): ReadonlySet<object> {
  const resources = new Set<object>()
  collectResourcesInto(payload, resources, new Set())
  for (const resource of resources) {
    managedResourceCounts.set(resource, (managedResourceCounts.get(resource) ?? 0) + 1)
  }
  return resources
}

/** 在资源包引用计数归零并卸载时解除登记。 */
export function unregisterManagedBundleResources(resources: ReadonlySet<object> | null): void {
  if (!resources || resources.size === 0) return
  for (const resource of resources) {
    const count = managedResourceCounts.get(resource) ?? 0
    if (count <= 1) {
      managedResourceCounts.delete(resource)
    } else {
      managedResourceCounts.set(resource, count - 1)
    }
  }
}

export function isManagedByAssetBundle(resource: object): boolean {
  return (managedResourceCounts.get(resource) ?? 0) > 0
}
