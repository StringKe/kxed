# `@kxed/capacitor` (CapacitorJS Host Scheme)

CapacitorJS host implementation for `kxed` covering iOS, Android, and TypeScript bridge layers.

## Structure

- `packages/capacitor/` (`@kxed/capacitor`):
  - `capacitorTransport`: Native `KxedRpc` transport (HTTP/SSE/WS, 256/32 backpressure ack, `AbortSignal` cancel -> `499 rpc_cancelled`, `Idempotency-Key`, `X-Kxed-Api`, `426 rpc_upgrade_required` trigger, offline `503 unavailable reason="offline"`).
  - `capacitorHybridTransport`: L1 local compute (`Capacitor Native Plugin` + `Rust->WASM Worker`) + optional L2 in-process UniFFI boundary (`uniffiExecutor`, strictly forbidding mobile loopback HTTP listeners) + `rpc_placement_conflict` verification.
  - `KxedUpdaterClient` & `OtaUpdaterStateMachine`: `/_delivery/...` Ed25519 + SHA-256 verification, monotonic `sequence` anti-replay revocation, `min_runtime` gating, A/B slots + `assets-cas/<sha256>` incremental pool, `notifyReady()` 10s rollback watchdog + bad-build blacklisting, `packs/<pack-id>` + LRU GC.
  - `KxedSubWebViewClient` & `subAppTransport`: Isolated sub-WebView lifecycle, `atDocumentStart` frozen `window.$kxedSubApp`, `kxed_sub_rpc` Capability ACL enforcement.
  - `unregisterResidualServiceWorkers` / `initCapacitorShell`: Automatic Service Worker cleanup on native shell boot.
- `ios/Sources/KxedCapacitorPlugin/`: Native Swift plugins (`KxedRpcPlugin`, `KxedUpdaterPlugin`, `KxedSubWebViewPlugin`, `KxedKeychainStore`, `KxedCryptoVerifier`).
- `android/src/main/java/dev/kxed/capacitor/`: Native Kotlin plugins (`KxedRpcPlugin`, `KxedUpdaterPlugin`, `KxedSubWebViewPlugin`, `KxedKeystoreStore`, `KxedCryptoVerifier`).
- `scripts/cap-preflight.mjs`: Pre-`cap sync` dev field stripper (`server.url`, `cleartext`, `devUrl`, `dev_origin`, `csp: null`) and native `sw.js` leak checker.
- `example/`: Reference integration bootstrap.

## Verification

```sh
cd packages/capacitor
npm install
npm test
npm run check
npm run build
```

Release preflight before `npx cap sync`:

```sh
node scripts/cap-preflight.mjs --strip --config ./capacitor.config.ts --out ./capacitor.config.json --android-manifest ./android/src/main/AndroidManifest.xml
```
