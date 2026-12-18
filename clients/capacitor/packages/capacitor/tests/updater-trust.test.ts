import { describe, expect, it, vi } from 'vitest'
import { OtaUpdaterStateMachine, type UpdaterRemoteFetcher } from '../src/index.js'
import {
  createEd25519Keypair,
  createMemoryStorage,
  fakeUnpackBundle,
  jsonBytes,
  nodeCrypto,
  packBundle,
  signedRelease,
  signedRevocations,
  type BundleEntry,
  type TestKeypair,
} from './updater-fixtures.js'

const html = Buffer.from('<html>genuine</html>')
const evil = Buffer.from('<script>steal()</script>')

function setup(kp: TestKeypair, remote: Partial<UpdaterRemoteFetcher>, entries: BundleEntry[] = [{ path: 'index.html', bytes: html }]) {
  const storage = createMemoryStorage()
  const release = signedRelease(kp, 2, entries)
  const unpackBundle = vi.fn(fakeUnpackBundle)
  const updater = new OtaUpdaterStateMachine({
    appId: 'dev.kxed.app',
    platform: 'android',
    runtimeVersion: '1.0.0',
    publicKeyBase64: kp.publicKeyBase64,
    initialBuild: 1,
    cas: storage.cas,
    slots: storage.slotAdapter,
    crypto: nodeCrypto,
    unpackBundle,
    remote: {
      fetchLatestJson: async () => release.latestBytes,
      fetchLatestSignature: async () => release.latestSignature,
      fetchRevocations: async () => signedRevocations(kp, { sequence: 1 }),
      fetchBundle: async () => release.bundleBytes,
      fetchCasAsset: async () => Buffer.from(''),
      ...remote,
    },
  })
  return { updater, release, unpackBundle, ...storage }
}

describe('OtaUpdaterStateMachine trust boundary', () => {
  it('rejects a replayed, validly signed latest.json served with swapped bundle bytes', async () => {
    const kp = createEd25519Keypair()
    const swapped = packBundle([{ path: 'index.html', bytes: evil }])
    const { updater, unpackBundle, writtenPaths, cas } = setup(kp, { fetchBundle: async () => swapped })

    expect(await updater.checkForUpdate()).toEqual({
      status: 'rejected',
      reason: 'bundle_sha256_mismatch',
      build: 2,
    })
    expect(unpackBundle).not.toHaveBeenCalled()
    expect(writtenPaths).toEqual([])
    expect(await cas.listEntries()).toEqual([])
    expect((await updater.getSnapshot()).stagedSlot).toBeUndefined()
  })

  it('decides from the verified bytes only: tampered latest.json bytes fail the signature', async () => {
    const kp = createEd25519Keypair()
    const genuine = signedRelease(kp, 2, [])
    const tampered = signedRelease(kp, 99, [])
    const { updater } = setup(kp, {
      fetchLatestJson: async () => tampered.latestBytes,
      fetchLatestSignature: async () => genuine.latestSignature,
    })

    expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: 'invalid_manifest_signature' })
  })

  it('ignores a forged revocation list with a huge sequence instead of locking out future updates', async () => {
    const kp = createEd25519Keypair()
    const attacker = createEd25519Keypair()
    let forged = true
    const { updater } = setup(kp, {
      fetchRevocations: async () =>
        forged ? signedRevocations(attacker, { sequence: Number.MAX_SAFE_INTEGER }) : signedRevocations(kp, { sequence: 3 }),
    })

    expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: 'invalid_revocation_signature' })
    expect((await updater.getSnapshot()).revocationSequence).toBe(0)

    forged = false
    expect((await updater.checkForUpdate()).status).toBe('staged')
    expect((await updater.getSnapshot()).revocationSequence).toBe(3)
  })

  it('refuses an unsigned empty list or a missing list once a signed list revoked the candidate', async () => {
    const kp = createEd25519Keypair()
    let served: 'signed' | 'forged_empty' | 'missing' = 'signed'
    const revokedSha = signedRelease(kp, 2, [{ path: 'index.html', bytes: html }]).manifest.package!.sha256
    const { updater } = setup(kp, {
      fetchRevocations: async () => {
        if (served === 'missing') return null
        if (served === 'forged_empty') {
          const bytes = jsonBytes({ app_id: 'dev.kxed.app', sequence: 9, revoked_keys: [], revoked_packages: [], updated_at_ms: 1 })
          return { bytes, signature: Buffer.alloc(64).toString('base64') }
        }
        // Exactly the snake_case body the delivery server serializes for `revocations.json`.
        return signedRevocations(kp, { sequence: 4, revoked_packages: [revokedSha.toUpperCase()] })
      },
    })

    expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: 'candidate_package_revoked', build: 2 })

    served = 'forged_empty'
    expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: 'invalid_revocation_signature' })

    served = 'missing'
    expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: 'revocation_list_missing' })
    expect((await updater.getSnapshot()).stagedSlot).toBeUndefined()
  })

  it('rejects a list signed by the same key for another app without moving the sequence', async () => {
    const kp = createEd25519Keypair()
    let foreign = true
    const { updater } = setup(kp, {
      fetchRevocations: async () =>
        foreign
          ? signedRevocations(kp, { app_id: 'other.app', sequence: Number.MAX_SAFE_INTEGER })
          : signedRevocations(kp, { sequence: 2 }),
    })

    expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: 'revocation_app_mismatch' })
    expect((await updater.getSnapshot()).revocationSequence).toBe(0)

    foreign = false
    expect((await updater.checkForUpdate()).status).toBe('staged')
    expect((await updater.getSnapshot()).revocationSequence).toBe(2)
  })

  it('accepts a missing revocation list before any list was published', async () => {
    const kp = createEd25519Keypair()
    const { updater } = setup(kp, { fetchRevocations: async () => null })
    expect((await updater.checkForUpdate()).status).toBe('staged')
  })

  it.each(['../escape.js', 'assets/../../escape.js', '/etc/passwd', 'assets\\..\\escape.js', 'a//b.js', './index.html', ''])(
    'rejects a signed bundle that unpacks to %j before writing anything',
    async (badPath) => {
      const kp = createEd25519Keypair()
      const { updater, writtenPaths, cas } = setup(kp, {}, [
        { path: 'index.html', bytes: html },
        { path: badPath, bytes: evil },
      ])

      expect(await updater.checkForUpdate()).toEqual({ status: 'rejected', reason: `unsafe_asset_path:${badPath}` })
      expect(writtenPaths).toEqual([])
      expect(await cas.listEntries()).toEqual([])
      expect((await updater.getSnapshot()).stagedSlot).toBeUndefined()
    },
  )
})
