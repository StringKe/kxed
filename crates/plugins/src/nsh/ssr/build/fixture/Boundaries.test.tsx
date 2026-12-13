import { expect, open, test } from "nsh/test";

test("server", async () => {
  const app = await open("./App.tsx", { platform: "web", host: { handlers: { "kx:head": null, "kx:draw": null } } });
  expect(app.host.posts().filter(post => post.name === "kx:draw")).toEqual([]);
  expect(app.texts()).toEqual(["SharedBody", "RenderedByServer", "LoadingButton"]);
  expect(app.layout("id:chart")).toMatchObject({ width: 80, height: 40 });
  expect(app.layout("id:second")).toMatchObject({ width: 30, height: 20 });
  expect(app.layout("id:unpacked")).toMatchObject({ width: 32, height: 22 });
  expect(app.layout("id:indexed")).toMatchObject({ width: 34, height: 24 });
  expect(app.shows("id:kx:server:report")).toBe(true);
  expect(app.shows("id:mark")).toBe(true);
  expect(app.shows("id:kx:client:button")).toBe(true);
  expect(app.host.posts().at(-1)).toEqual({
    name: "kx:head",
    data: { title: "PageTitle", description: "PageDescription", lang: "zh-CN", meta: [] },
  });
});

test("browser", async () => {
  const app = await open("./App.tsx", { platform: "web", host: { handlers: { "kx:draw": null } } });
  const draws = app.host.posts().map(post => post.data);
  expect(draws).toContain("unpacked");
  expect(draws).toContain("indexed");
  expect(app.texts()).toEqual(["SharedBody", "RenderedByBrowser"]);
  expect(app.layout("id:chart")).toMatchObject({ width: 80, height: 40 });
  expect(app.layout("id:second")).toMatchObject({ width: 30, height: 20 });
  const size = () => app.layout("id:kx:server:report")?.height;
  await app.host.send("kx:measure", { id: "report", height: 52.2 });
  expect(size()).toBe(53);
  await app.host.send("kx:measure", { id: "other", height: 18 });
  expect(size()).toBe(53);
  await app.host.send("kx:measure", { id: "report", height: 25 });
  expect(size()).toBe(25);
  await app.host.send("kx:measure", { id: "fixed", height: 73 });
  expect(app.layout("id:kx:server:fixed")?.height).toBe(30);
});
