export function stripDevConfigFields(rawConfig: Record<string, unknown>): {
  config: Record<string, unknown>
  stripped: string[]
}

export function validateReleaseCapacitorConfig(config: unknown): {
  ok: boolean
  errors: string[]
}

export function validateNativeArtifacts(options?: {
  webDir?: string | null
  androidManifestPath?: string | null
  iosInfoPlistPath?: string | null
}): {
  ok: boolean
  errors: string[]
}
