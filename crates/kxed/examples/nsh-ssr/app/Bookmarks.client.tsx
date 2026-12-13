import { signal, Text, View } from "nsh";

export function Bookmarks() {
  const saved = signal(false);
  return (
    <View testID="bookmark" role="button" onPress={() => saved.set(!saved())}
      style={{ padding: 14, borderRadius: 10, backgroundColor: "#086450", alignItems: "center" }}>
      <Text style={{ color: "#ffffff", fontSize: 16 }}>{saved() ? "已收藏" : "收藏路线"}</Text>
    </View>
  );
}
