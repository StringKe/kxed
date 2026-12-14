import type { CasStoreAdapter, SlotStorageAdapter } from './updater-client.js'
import type { LruCleanupResult, PackManifest, SlotName } from './types.js'

/** Evicts orphan CAS entries then LRU pack entries without touching active/rollback slots. */
export async function cleanupCasLru(params: {
  maxBytes: number
  activeSlot: SlotName
  lastHealthySlot: SlotName
  cas: CasStoreAdapter
  slots: SlotStorageAdapter
  installedPacks: Map<string, PackManifest>
  packHashes: Map<string, string[]>
}): Promise<LruCleanupResult> {
  const { maxBytes, activeSlot, lastHealthySlot, cas, slots, installedPacks, packHashes } = params
  const protectedHashes = new Set<string>()
  if (activeSlot === 'slot-a' || activeSlot === 'slot-b') {
    for (const h of await slots.listSlotHashes(activeSlot)) {
      protectedHashes.add(h.toLowerCase())
    }
  }
  if (lastHealthySlot === 'slot-a' || lastHealthySlot === 'slot-b') {
    for (const h of await slots.listSlotHashes(lastHealthySlot)) {
      protectedHashes.add(h.toLowerCase())
    }
  }

  const activePackHashes = new Set<string>()
  for (const hashes of packHashes.values()) {
    for (const h of hashes) activePackHashes.add(h.toLowerCase())
  }

  const entries = await cas.listEntries()
  let totalBytes = entries.reduce((sum, e) => sum + e.size, 0)
  const evictedHashes: string[] = []
  let freedBytes = 0

  for (const entry of entries) {
    const key = entry.sha256.toLowerCase()
    if (!protectedHashes.has(key) && !activePackHashes.has(key)) {
      await cas.delete(entry.sha256)
      evictedHashes.push(entry.sha256)
      freedBytes += entry.size
      totalBytes -= entry.size
    }
  }

  if (totalBytes > maxBytes) {
    const remaining = (await cas.listEntries())
      .filter((e) => !protectedHashes.has(e.sha256.toLowerCase()))
      .sort((a, b) => a.lastAccessedAtMs - b.lastAccessedAtMs)

    for (const entry of remaining) {
      if (totalBytes <= maxBytes) break
      await cas.delete(entry.sha256)
      evictedHashes.push(entry.sha256)
      freedBytes += entry.size
      totalBytes -= entry.size
      for (const [packId, hashes] of [...packHashes.entries()]) {
        if (hashes.some((h) => h.toLowerCase() === entry.sha256.toLowerCase())) {
          installedPacks.delete(packId)
          packHashes.delete(packId)
        }
      }
    }
  }

  return {
    evictedHashes,
    freedBytes,
    remainingBytes: Math.max(0, totalBytes),
  }
}
