import { Image, Text, View } from "nsh";
import mark from "./mark.svg";

console.log("RunReportOnlyOnServer");

export function Report() {
  return <View><Image src={mark} testID="mark" /><Text>RenderedByServer</Text></View>;
}
