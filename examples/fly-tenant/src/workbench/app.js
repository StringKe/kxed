async function main() {
  const context = await fetch("__context", { credentials: "same-origin" }).then((r) => r.json());
  document.getElementById("greeting").textContent = context.data.greeting;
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
