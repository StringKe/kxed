window.__kxedBench = {
  errors: [],
  morphs: [],
  connected: new Promise((resolve) => window.addEventListener('livecell:connected', () => resolve(performance.now()), { once: true })),
}
let morphStarted = 0
window.addEventListener('kxed:morph.updating', () => (morphStarted = performance.now()))
window.addEventListener('kxed:morph.updated', () => window.__kxedBench.morphs.push(performance.now() - morphStarted))
window.addEventListener('livecell:error', (event) => window.__kxedBench.errors.push(String((event.detail && event.detail.message) || event.detail)))
