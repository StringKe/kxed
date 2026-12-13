import { host, Text, View } from "nsh";
import { Link } from "nsh/base";

export function Credit() {
  return (
    <View style={{ gap: 8 }}>
      <Text testID="credit" style={{ color: "#4d6861", fontSize: 14 }}>摘自「沿途手记」春季步行特辑，海拔图仅作示意。</Text>
      <Link testID="next" href={String(host.params.next)}>
        <Text style={{ color: "#086450", fontSize: 15 }}>读另一篇手记</Text>
      </Link>
    </View>
  );
}
