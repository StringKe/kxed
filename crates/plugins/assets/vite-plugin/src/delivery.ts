import crypto from 'node:crypto'
import fs from 'node:fs/promises'
import path from 'node:path'
import zlib from 'node:zlib'
import { atomicWriteIfChanged } from './contract.ts'
import type { ResolvedDeliveryPackOptions } from './options.ts'

export interface AssetManifestEntry {
  path: string
  sha256: string
  size: number
}

export interface AssetManifest {
  build: number
  version: string
  min_runtime: string
  files: AssetManifestEntry[]
}

export interface BundleManifest {
  build: number
  version: string
  min_runtime: string
  sha256: string
  size: number
  file: string
}

export interface PackManifest {
  id: string
  version: string
  build: number
  min_shell_build: number
  sha256: string
  size: number
  file: string
  files: AssetManifestEntry[]
  entry?: string
  permissions?: string[]
  connect_src?: string[]
}

export interface DeliveryBuildResult {
  assetManifestPath: string
  assetManifest: AssetManifest
  bundlePath: string
  bundleManifestPath: string
  bundleManifest: BundleManifest
  strippedFiles: string[]
  packs: {
    id: string
    packPath: string
    manifestPath: string
    manifest: PackManifest
  }[]
}

interface CollectedFile {
  relPath: string
  content: Buffer
  sha256: string
  size: number
}

// 确定性 ZIP：固定 1980-01-01 00:00:00 DOS 时间戳，保证相同产物每次打包拥有完全一致的 SHA-256。
const FIXED_DOS_TIME = 0
const FIXED_DOS_DATE = 0x0021

const CRC_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    }
    table[i] = c >>> 0
  }
  return table
})()

function crc32(buf: Buffer): number {
  let crc = 0xffffffff
  for (let i = 0; i < buf.length; i++) {
    crc = CRC_TABLE[(crc ^ buf[i]) & 0xff] ^ (crc >>> 8)
  }
  return (crc ^ 0xffffffff) >>> 0
}

export function buildZipArchive(entries: readonly { path: string; data: Buffer }[]): Buffer {
  const sorted = [...entries].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0))
  const localParts: Buffer[] = []
  const centralParts: Buffer[] = []
  let offset = 0

  for (const entry of sorted) {
    const nameBytes = Buffer.from(entry.path.replace(/\\/g, '/'), 'utf8')
    const raw = entry.data
    const compressed = zlib.deflateRawSync(raw)
    const useDeflate = compressed.length < raw.length
    const method = useDeflate ? 8 : 0
    const payload = useDeflate ? compressed : raw
    const crc = crc32(raw)

    const localHeader = Buffer.alloc(30)
    localHeader.writeUInt32LE(0x04034b50, 0)
    localHeader.writeUInt16LE(20, 4)
    localHeader.writeUInt16LE(0x0800, 6) // UTF-8 filename flag
    localHeader.writeUInt16LE(method, 8)
    localHeader.writeUInt16LE(FIXED_DOS_TIME, 10)
    localHeader.writeUInt16LE(FIXED_DOS_DATE, 12)
    localHeader.writeUInt32LE(crc, 14)
    localHeader.writeUInt32LE(payload.length, 18)
    localHeader.writeUInt32LE(raw.length, 22)
    localHeader.writeUInt16LE(nameBytes.length, 26)
    localHeader.writeUInt16LE(0, 28)

    localParts.push(localHeader, nameBytes, payload)

    const centralHeader = Buffer.alloc(46)
    centralHeader.writeUInt32LE(0x02014b50, 0)
    centralHeader.writeUInt16LE(20, 4)
    centralHeader.writeUInt16LE(20, 6)
    centralHeader.writeUInt16LE(0x0800, 8)
    centralHeader.writeUInt16LE(method, 10)
    centralHeader.writeUInt16LE(FIXED_DOS_TIME, 12)
    centralHeader.writeUInt16LE(FIXED_DOS_DATE, 14)
    centralHeader.writeUInt32LE(crc, 16)
    centralHeader.writeUInt32LE(payload.length, 20)
    centralHeader.writeUInt32LE(raw.length, 24)
    centralHeader.writeUInt16LE(nameBytes.length, 28)
    centralHeader.writeUInt16LE(0, 30)
    centralHeader.writeUInt16LE(0, 32)
    centralHeader.writeUInt16LE(0, 34)
    centralHeader.writeUInt16LE(0, 36)
    centralHeader.writeUInt32LE(0, 38)
    centralHeader.writeUInt32LE(offset, 42)

    centralParts.push(centralHeader, nameBytes)
    offset += localHeader.length + nameBytes.length + payload.length
  }

  const centralDir = Buffer.concat(centralParts)
  const eocd = Buffer.alloc(22)
  eocd.writeUInt32LE(0x06054b50, 0)
  eocd.writeUInt16LE(0, 4)
  eocd.writeUInt16LE(0, 6)
  eocd.writeUInt16LE(sorted.length, 8)
  eocd.writeUInt16LE(sorted.length, 10)
  eocd.writeUInt32LE(centralDir.length, 12)
  eocd.writeUInt32LE(offset, 16)
  eocd.writeUInt16LE(0, 20)

  return Buffer.concat([...localParts, centralDir, eocd])
}

export async function collectDirectoryFiles(rootDir: string): Promise<CollectedFile[]> {
  const out: CollectedFile[] = []
  async function walk(current: string, prefix: string): Promise<void> {
    const entries = await fs.readdir(current, { withFileTypes: true })
    entries.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
    for (const entry of entries) {
      const fullPath = path.join(current, entry.name)
      const relPath = prefix ? `${prefix}/${entry.name}` : entry.name
      if (entry.isDirectory()) {
        await walk(fullPath, relPath)
      } else if (entry.isFile()) {
        const content = await fs.readFile(fullPath)
        const sha256 = crypto.createHash('sha256').update(content).digest('hex')
        out.push({ relPath, content, sha256, size: content.length })
      }
    }
  }
  await walk(rootDir, '')
  return out
}

function isExcludedSwFile(relPath: string, excludeSwFiles: readonly string[]): boolean {
  const normalized = relPath.replace(/\\/g, '/')
  return excludeSwFiles.some((pattern) => {
    const clean = pattern.replace(/^\/+/, '')
    return normalized === clean || normalized.endsWith(`/${clean}`)
  })
}

async function atomicWriteBuffer(outPath: string, data: Buffer): Promise<void> {
  await fs.mkdir(path.dirname(outPath), { recursive: true })
  const tmpPath = `${outPath}.tmp-${process.pid}-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`
  try {
    await fs.writeFile(tmpPath, data)
    await fs.rename(tmpPath, outPath)
  } catch (err) {
    await fs.unlink(tmpPath).catch(() => undefined)
    throw err
  }
}

export interface BuildDeliveryParams {
  webDir: string
  outDir: string
  build: number
  version: string
  minRuntime: string
  excludeSwFiles?: readonly string[]
  packs?: readonly ResolvedDeliveryPackOptions[]
}

export async function buildDeliveryArtifacts(params: BuildDeliveryParams): Promise<DeliveryBuildResult> {
  const excludeSw = params.excludeSwFiles ?? ['sw.js']
  const allWebFiles = await collectDirectoryFiles(params.webDir)
  const strippedFiles: string[] = []
  const keptWebFiles: CollectedFile[] = []

  for (const file of allWebFiles) {
    if (file.relPath === 'asset-manifest.json') continue
    if (isExcludedSwFile(file.relPath, excludeSw)) {
      strippedFiles.push(file.relPath)
      continue
    }
    keptWebFiles.push(file)
  }

  const assetManifest: AssetManifest = {
    build: params.build,
    version: params.version,
    min_runtime: params.minRuntime,
    files: keptWebFiles.map((f) => ({ path: f.relPath, sha256: f.sha256, size: f.size })),
  }
  const assetManifestPath = path.join(params.webDir, 'asset-manifest.json')
  const assetManifestJson = JSON.stringify(assetManifest, null, 2) + '\n'
  await atomicWriteIfChanged(assetManifestPath, assetManifestJson)

  const bundleEntries = [...keptWebFiles.map((f) => ({ path: f.relPath, data: f.content })), { path: 'asset-manifest.json', data: Buffer.from(assetManifestJson, 'utf8') }]
  const bundleZip = buildZipArchive(bundleEntries)
  const bundleSha256 = crypto.createHash('sha256').update(bundleZip).digest('hex')
  const bundlePath = path.join(params.outDir, 'bundle.kxpkg.zip')
  await atomicWriteBuffer(bundlePath, bundleZip)

  const bundleManifest: BundleManifest = {
    build: params.build,
    version: params.version,
    min_runtime: params.minRuntime,
    sha256: bundleSha256,
    size: bundleZip.length,
    file: 'bundle.kxpkg.zip',
  }
  const bundleManifestPath = path.join(params.outDir, 'bundle.json')
  await atomicWriteIfChanged(bundleManifestPath, JSON.stringify(bundleManifest, null, 2) + '\n')

  const packResults: DeliveryBuildResult['packs'] = []
  for (const pack of params.packs ?? []) {
    if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(pack.id) || pack.id.includes('..')) {
      throw new Error(`[kxed] 非法 delivery pack.id "${pack.id}"：仅允许字母、数字、点、下划线与连字符且禁止 ".."`)
    }
    const packFilesRaw = await collectDirectoryFiles(pack.dir)
    const packFiles = packFilesRaw.filter((f) => !isExcludedSwFile(f.relPath, excludeSw))
    const packZip = buildZipArchive(packFiles.map((f) => ({ path: f.relPath, data: f.content })))
    const packSha256 = crypto.createHash('sha256').update(packZip).digest('hex')
    const packDir = path.join(params.outDir, 'packs', pack.id)
    const packPath = path.join(packDir, 'pack.kxpkg.zip')
    await atomicWriteBuffer(packPath, packZip)

    const packManifest: PackManifest = {
      id: pack.id,
      version: pack.version,
      build: pack.build,
      min_shell_build: pack.minShellBuild,
      sha256: packSha256,
      size: packZip.length,
      file: 'pack.kxpkg.zip',
      files: packFiles.map((f) => ({ path: f.relPath, sha256: f.sha256, size: f.size })),
      ...(pack.entry ? { entry: pack.entry } : {}),
      ...(pack.permissions ? { permissions: [...pack.permissions] } : {}),
      ...(pack.connectSrc ? { connect_src: [...pack.connectSrc] } : {}),
    }
    const manifestPath = path.join(packDir, 'pack.json')
    await atomicWriteIfChanged(manifestPath, JSON.stringify(packManifest, null, 2) + '\n')
    packResults.push({ id: pack.id, packPath, manifestPath, manifest: packManifest })
  }

  return {
    assetManifestPath,
    assetManifest,
    bundlePath,
    bundleManifestPath,
    bundleManifest,
    strippedFiles,
    packs: packResults,
  }
}
