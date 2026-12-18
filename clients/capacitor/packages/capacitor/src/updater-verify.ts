import type { UpdaterCryptoAdapter, UpdaterRemoteFetcher } from './updater-client.js'
import type { RevocationList } from './types.js'

const decoder = new TextDecoder()

/** Decisions must come from the exact bytes that were verified, never from a separately supplied object. */
export function parseJsonBytes<T>(bytes: Uint8Array): T {
  return JSON.parse(decoder.decode(bytes)) as T
}

/** Slot adapters resolve these against the slot directory, so anything that can climb out is refused. */
export function isSafeSlotPath(path: string): boolean {
  if (!path || path.startsWith('/') || path.includes('\\') || path.includes('\0')) return false
  return path.split('/').every((segment) => segment !== '' && segment !== '.' && segment !== '..')
}

export function isRevoked(list: RevocationList | undefined, sha256?: string, keyId?: string): boolean {
  if (!list) return false
  const sha = sha256?.toLowerCase()
  const key = keyId?.toLowerCase()
  if (sha && list.revoked_packages.some((x) => x.toLowerCase() === sha)) return true
  if (key && list.revoked_keys.some((x) => x.toLowerCase() === key)) return true
  return false
}

export type RevocationOutcome = { ok: true; list?: RevocationList } | { ok: false; reason: string }

/** Verifies `revocations.json` against `revocations.json.sig` before its sequence or entries are trusted. */
export async function loadVerifiedRevocations(
  remote: UpdaterRemoteFetcher,
  crypto: UpdaterCryptoAdapter,
  publicKeyBase64: string,
  appId: string,
  lastSequence: number | undefined,
): Promise<RevocationOutcome> {
  const fetched = await remote.fetchRevocations()
  if (!fetched) {
    // The server answers 404 until a list is published; once one was seen, losing it would un-revoke packages.
    return lastSequence === undefined ? { ok: true } : { ok: false, reason: 'revocation_list_missing' }
  }
  if (!(await crypto.verifyEd25519(publicKeyBase64, fetched.bytes, fetched.signature))) {
    return { ok: false, reason: 'invalid_revocation_signature' }
  }
  const list = parseJsonBytes<RevocationList>(fetched.bytes)
  // One release key may sign lists for several apps; another app's higher sequence must not lock this one out.
  if (list.app_id !== appId) return { ok: false, reason: 'revocation_app_mismatch' }
  if (lastSequence !== undefined && list.sequence < lastSequence) {
    return { ok: false, reason: 'revocation_sequence_rollback' }
  }
  return { ok: true, list }
}
