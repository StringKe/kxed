import { createHash, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto'
import type {
  CasStoreAdapter,
  DeliveryManifest,
  RevocationList,
  SlotName,
  SlotStorageAdapter,
  UpdaterCryptoAdapter,
} from '../src/index.js'

export function sha256(bytes: Uint8Array): string {
  return createHash('sha256').update(bytes).digest('hex')
}

export function jsonBytes(value: unknown): Uint8Array {
  return Buffer.from(JSON.stringify(value))
}

export function createEd25519Keypair() {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const spki = publicKey.export({ format: 'der', type: 'spki' })
  // Last 32 bytes of Ed25519 SPKI DER are the raw public key
  const rawPub = spki.subarray(spki.length - 32)
  return {
    publicKeyBase64: rawPub.toString('base64'),
    signPayload(payload: Uint8Array): string {
      return sign(null, payload, privateKey).toString('base64')
    },
  }
}

export type TestKeypair = ReturnType<typeof createEd25519Keypair>

export const nodeCrypto: UpdaterCryptoAdapter = {
  async sha256Hex(bytes) {
    return sha256(bytes)
  },
  async verifyEd25519(publicKeyBase64, payload, signatureBase64) {
    const raw = Buffer.from(publicKeyBase64, 'base64')
    if (raw.length !== 32) return false
    // Wrap raw 32-byte Ed25519 key in SPKI DER prefix 302a300506032b6570032100
    const spkiPrefix = Buffer.from('302a300506032b6570032100', 'hex')
    const keyObj = createPublicKey({ key: Buffer.concat([spkiPrefix, raw]), format: 'der', type: 'spki' })
    return verify(null, payload, keyObj, Buffer.from(signatureBase64, 'base64'))
  },
}

/** Mirrors the delivery server: `revocations.json` bytes plus the detached signature from `revocations.json.sig`. */
export function signedRevocations(kp: TestKeypair, list: Partial<RevocationList> & { sequence: number }) {
  const bytes = jsonBytes({
    app_id: 'dev.kxed.app',
    revoked_keys: [],
    revoked_packages: [],
    updated_at_ms: 1000,
    ...list,
  })
  return { bytes, signature: kp.signPayload(bytes) }
}

export type BundleEntry = { path: string; bytes: Uint8Array }

/** Stand-in for the server's zip bundle: any byte encoding works because the state machine only hashes it and hands it to `unpackBundle`. */
export function packBundle(entries: BundleEntry[]): Uint8Array {
  return jsonBytes(entries.map((e) => ({ path: e.path, data: Buffer.from(e.bytes).toString('base64') })))
}

export async function fakeUnpackBundle(bundle: Uint8Array): Promise<BundleEntry[]> {
  const raw = JSON.parse(Buffer.from(bundle).toString('utf8')) as Array<{ path: string; data: string }>
  return raw.map((e) => ({ path: e.path, bytes: Buffer.from(e.data, 'base64') }))
}

/** Builds a signed release whose `package.sha256` is the digest of the whole bundle, as the delivery server publishes it. */
export function signedRelease(kp: TestKeypair, build: number, entries: BundleEntry[], minRuntime = '1.0.0') {
  const bundleBytes = packBundle(entries)
  const manifest: DeliveryManifest = {
    version: `1.0.${build}`,
    build,
    publishedAt: 1000,
    package: {
      url: `assets/bundle-${build}.zip`,
      sha256: sha256(bundleBytes),
      size: bundleBytes.byteLength,
      build,
      minRuntime,
    },
  }
  const latestBytes = jsonBytes(manifest)
  return { manifest, latestBytes, latestSignature: kp.signPayload(latestBytes), bundleBytes }
}

export function createMemoryStorage() {
  const casMap = new Map<string, { bytes: Uint8Array; lastAccessedAtMs: number }>()
  const slots: Record<'slot-a' | 'slot-b', Map<string, string>> = {
    'slot-a': new Map(),
    'slot-b': new Map(),
  }
  const basePathHistory: Array<{ slot: SlotName; clearHttpCache: boolean }> = []
  const writtenPaths: string[] = []

  const cas: CasStoreAdapter = {
    async has(hash) {
      return casMap.has(hash.toLowerCase())
    },
    async get(hash) {
      return casMap.get(hash.toLowerCase())?.bytes
    },
    async put(hash, bytes) {
      casMap.set(hash.toLowerCase(), { bytes, lastAccessedAtMs: Date.now() })
    },
    async delete(hash) {
      casMap.delete(hash.toLowerCase())
    },
    async listEntries() {
      return [...casMap.entries()].map(([h, v]) => ({
        sha256: h,
        size: v.bytes.byteLength,
        lastAccessedAtMs: v.lastAccessedAtMs,
      }))
    },
    async touch(hash, accessedAtMs) {
      const entry = casMap.get(hash.toLowerCase())
      if (entry) entry.lastAccessedAtMs = accessedAtMs
    },
  }

  const slotAdapter: SlotStorageAdapter = {
    async writeSlotFile(slot, relativePath, hash) {
      writtenPaths.push(relativePath)
      slots[slot].set(relativePath, hash.toLowerCase())
    },
    async clearSlot(slot) {
      slots[slot].clear()
    },
    async listSlotHashes(slot) {
      if (slot === 'builtin') return []
      return [...slots[slot].values()]
    },
    async switchBasePath(slot, clearOriginHttpCache) {
      basePathHistory.push({ slot, clearHttpCache: clearOriginHttpCache })
    },
  }

  return { cas, slotAdapter, slots, basePathHistory, writtenPaths }
}
