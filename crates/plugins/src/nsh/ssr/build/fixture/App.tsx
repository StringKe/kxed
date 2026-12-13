import { mount, Canvas as Chart, Text, View } from "nsh";
import * as Nsh from "nsh";
import { Window } from "nsh/desktop";
import { Head } from "nsh/web";
import { ClientOnly, ServerOnly as Static } from "kxed/nsh";
import { Button } from "./Button.client";
import { Report } from "./Report.server";

const { Canvas, Text: Label } = Nsh;
const Indexed = Nsh["Canvas"];

function App() {
  return (
    <View>
      <Head title="BaseTitle" lang="zh-CN" />
      <Head title="PageTitle" description="PageDescription" />
      <Text>SharedBody</Text>
      <Chart style={{ width: 80, height: 40 }} testID="chart" draw={ctx => ctx.fillRect(0, 0, 40, 20)} />
      <Nsh.Canvas style={{ width: 30, height: 20 }} testID="second" draw={ctx => ctx.strokeRect(0, 0, 30, 20)} />
      <Canvas style={{ width: 32, height: 22 }} testID="unpacked" draw={() => Nsh.host.post("kx:draw", "unpacked")}>
        <Label>UnpackedCanvasChild</Label>
      </Canvas>
      <Indexed style={{ width: 34, height: 24 }} testID="indexed" draw={() => Nsh.host.post("kx:draw", "indexed")}>
        <Label>IndexedCanvasChild</Label>
      </Indexed>
      <Static id="report"><Report /></Static>
      <Static id="fixed" style={{ height: 30 }} />
      <ClientOnly id="button" fallback={<Text>LoadingButton</Text>}>
        <Button />
      </ClientOnly>
    </View>
  );
}

mount(() => <Window id="main">{App}</Window>);
