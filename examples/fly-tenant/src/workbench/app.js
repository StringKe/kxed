async function main() {
  const context = await fetch("__context", { credentials: "same-origin" }).then((r) => r.json());
  document.getElementById("greeting").textContent = context.data.greeting;
  const full = context.pattern.endsWith("/full");
  const link = document.getElementById("switch");
  link.href = full ? context.path.replace(/\/full$/, "") : `${context.path}/full`;
  link.textContent = full ? context.data.leave_full : context.data.open_full;
  const reply = await fetch("__rpc/workbench.whoami", {
    method: "POST",
    credentials: "same-origin",
    headers: { "content-type": "application/json", "x-csrf-token": context.csrf_token },
    body: "{}",
  });
  const body = await reply.json();
  document.getElementById("whoami").textContent = reply.ok
    ? `${body.subject} @ ${body.tenant}`
    : `${body.status} ${body.error}: ${body.message}`;
}

main();
