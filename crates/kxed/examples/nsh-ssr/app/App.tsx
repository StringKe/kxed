import { Canvas, host, mount, Scroll, signal, Text, View } from "nsh";
import { Window } from "nsh/desktop";
import { Input } from "nsh/base";
import { Head } from "nsh/web";
import { ClientOnly, ServerOnly } from "kxed/nsh";
import { Bookmarks } from "./Bookmarks.client";
import { Credit } from "./Credit.server";

function App() {
  const title = String(host.params.title);
  const text = String(host.params.text);
  const minutes = Number(host.params.minutes);
  const draft = signal("");
  return (
    <Scroll style={{ flex: 1, backgroundColor: "#f2f6f4" }}>
      <Head title={title + " · 沿途手记"} description={text} lang="zh-CN" />
      <View style={{ padding: 24, gap: 16 }} testID="article">
        <Text style={{ color: "#087b63", fontWeight: "700", fontSize: 14 }}>沿途手记　/　步行路线</Text>
        <Text role="header" accessibilityLevel={1} testID="title"
          style={{ fontSize: 30, fontWeight: "700", color: "#102f29" }}>{title}</Text>
        <Text testID="story" web={{ element: "p" }} style={{ color: "#324d46", fontSize: 18, lineHeight: 30 }}>{text}</Text>
        <View style={{ backgroundColor: "#ffffff", padding: 16, borderRadius: 14, gap: 10 }}>
          <Text style={{ fontSize: 15, color: "#245a4d" }}>沿途海拔　·　步行约 {minutes} 分钟</Text>
          <Canvas testID="profile" style={{ height: 72 }} draw={(ctx, { width, height }) => {
            const points = [6, 9, 12, 10, 14, 17, 12, 9, 8, 9, 11, 15, 17, 21, 23, 19, 16, 12, 8, 5];
            const step = width / points.length;
            ctx.fillStyle = "#15997d";
            points.forEach((v, i) => {
              const h = height * v / 24;
              ctx.fillRect(i * step, height - h, step - 3, h);
            });
          }} />
        </View>
        <ServerOnly id="credit"><Credit /></ServerOnly>
        <Input testID="draft" placeholder="记下沿途见闻" value={draft()}
          onChange={({ value }) => draft.set(value)}
          style={{ height: 48, paddingHorizontal: 12, borderRadius: 10, backgroundColor: "#ffffff", color: "#123e33", fontSize: 16 }} />
        <Text testID="echo" style={{ fontSize: 14, color: "#46625b" }}>我的笔记　{draft() || "还没有内容"}</Text>
        <ClientOnly id="bookmark" fallback={<Text style={{ color: "#46625b" }}>启用客户端后可收藏路线</Text>}>
          <Bookmarks />
        </ClientOnly>
      </View>
    </Scroll>
  );
}

mount(() => <Window id="main">{App}</Window>);
