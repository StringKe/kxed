export function patchPage(source) {
  function replace(anchor, replacement) {
    const parts = source.split(anchor);
    if (parts.length !== 2) {
      throw new Error("nsh Web 0.9.0 的浏览器 Head 实现与补丁不匹配：" + anchor);
    }
    source = parts.join(replacement);
  }
  replace("const heads = [];", `const heads = [];
  const defaults = document.getElementById("kx-nsh-defaults");
  const initialPath = defaults && document.location.pathname;
  const initialHead = defaults && JSON.parse(defaults.textContent);`);
  replace("const head = {};", `const landing = initialHead &&
      (player.pageUrl ? new URL(player.pageUrl).pathname : document.location.pathname) === initialPath;
    const head = landing ? { ...initialHead } : {};`);
  replace('if (head.description != null) add("meta",',
    'if (head.description != null && (!landing || !meta.has("name:description"))) add("meta",');
  return source;
}
