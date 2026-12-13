async (events, warmup, echoUrl) => {
  const limit = (promise, what) => Promise.race([promise, new Promise((_, reject) => setTimeout(() => reject(new Error(`${what} timed out`)), 5000))])
  const socket = new WebSocket(echoUrl)
  await limit(new Promise((resolve, reject) => {
    socket.onopen = resolve
    socket.onerror = () => reject(new Error('echo socket failed'))
  }), 'echo socket open')
  const payload = 'x'.repeat(64)
  const echoes = []
  for (let index = 0; index < warmup + events; index += 1) {
    const reply = limit(new Promise((resolve) => { socket.onmessage = (message) => resolve(message.data) }), 'echo reply')
    const started = performance.now()
    socket.send(payload)
    if ((await reply) !== payload) throw new Error('echo payload mismatch')
    if (index >= warmup) echoes.push(performance.now() - started)
  }
  socket.close()
  return echoes
}
