export function boundaryKey(kind: "server" | "client", id: string) {
  if (typeof id !== "string" || !id.trim()) {
    throw new Error("渲染边界需要非空 id");
  }
  return "kx:" + kind + ":" + id;
}
