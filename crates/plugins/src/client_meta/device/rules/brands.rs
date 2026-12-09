//! 内置国产手机品牌、海外主流机型及特殊终端（平板/电视/主机/穿戴设备）识别规则。

use super::{compile_static_regex, CompiledDeviceRule};
use crate::client_meta::device::DeviceKind;

type DeviceRuleDef = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<DeviceKind>,
);

pub(super) fn compile_devices() -> Vec<CompiledDeviceRule> {
    let defs: &[DeviceRuleDef] = &[
        (
            r"(?i)AppleTV",
            Some("Apple"),
            Some("Apple TV"),
            Some(DeviceKind::Tv),
        ),
        (
            r"(?i)PlayStation\s*(\d)",
            Some("Sony"),
            Some("PlayStation $1"),
            Some(DeviceKind::Console),
        ),
        (
            r"(?i)\bXbox\b",
            Some("Microsoft"),
            Some("Xbox"),
            Some(DeviceKind::Console),
        ),
        (
            r"(?i)Nintendo Switch",
            Some("Nintendo"),
            Some("Switch"),
            Some(DeviceKind::Console),
        ),
        (
            r"(?i)Apple Watch|Watch\d+,\d+",
            Some("Apple"),
            Some("Apple Watch"),
            Some(DeviceKind::Wearable),
        ),
        (r"(?i)Wear OS", None, None, Some(DeviceKind::Wearable)),
        (
            r"(?i)SMART-TV|SmartTV|GoogleTV|BRAVIA|AFT[A-Z0-9]+|MIBOX",
            None,
            None,
            Some(DeviceKind::Tv),
        ),
        (
            r"\biPad\b",
            Some("Apple"),
            Some("iPad"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"\biPhone\b",
            Some("Apple"),
            Some("iPhone"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\biPod\b",
            Some("Apple"),
            Some("iPod"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(MatePad[^;)]*)",
            Some("Huawei"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"(?i)\b(MagicPad[^;)]*)",
            Some("Honor"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"(?i)\b(?:Xiaomi|Mi)\s*(Pad[^;)]*)",
            Some("Xiaomi"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"(?i)\b(OPPO\s*Pad[^;)]*)",
            Some("OPPO"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"(?i)\b(vivo\s*Pad[^;)]*)",
            Some("vivo"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"\b(SM-(?:T|X)[0-9A-Z]+)\b",
            Some("Samsung"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"\b(Pixel Tablet)\b",
            Some("Google"),
            Some("$1"),
            Some(DeviceKind::Tablet),
        ),
        (
            r"(?i)\bHONOR[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,24})",
            Some("Honor"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b((?:PGT|BVL|ELP|VER|REA|FNE|NTH|LGE|RMO|MGI|ANY|BLK|ALI|LGN|SDY)-[A-Z0-9]{2,6})\b",
            Some("Honor"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\bHUAWEI[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,24})",
            Some("Huawei"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b((?:NOH|ANA|ELS|OCE|TAS|LIO|VOG|ELE|ALN|BRA|ALT|JAD|CET|BAL|DCO|LNA|MNA|HBN|GRL|PLA|ABR|FOA|MGA|NAM|NCO|VLI|LYA|EVR|CLT|EML)-[A-Z0-9]{2,6})\b",
            Some("Huawei"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(?:OnePlus|ONEPLUS)[\s_-]*([A-Z0-9][A-Z0-9 _-]{1,24})",
            Some("OnePlus"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b((?:PHB110|PJD110|PJZ110|PGP110|PHP110|PHK110|PKR110|PJA110|NE221[0-9]|LE21[0-9]{2}|KB200[0-9]|IN20[0-9]{2}|GM19[0-9]{2}|HD19[0-9]{2}))\b",
            Some("OnePlus"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(Redmi(?:\s+[A-Z0-9][A-Z0-9 +_-]{0,20})?)",
            Some("Redmi"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(22021211RC|22041216C|22101316C|23049RAD8C|23078RKD5C|23113RKC6C|23117RK66C|24069RA21C|24117RK2CC|M2012K11AC)\b",
            Some("Redmi"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\bXiaomi[\s_-]+([A-Z0-9][A-Z0-9 +_-]{1,24})",
            Some("Xiaomi"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(Mi\s+[0-9A-Z][0-9A-Za-z +_-]{0,18}|MIX\s*[0-9A-Za-z +_-]{1,16})",
            Some("Xiaomi"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b((?:M20|M21|210|220|221|230|231|240|241|250)[0-9A-Z]{4,7}[A-Z])\b",
            Some("Xiaomi"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\brealme[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            Some("Realme"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(RMX[0-9]{4}[A-Z0-9]{0,2})\b",
            Some("Realme"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\bOPPO[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,24})",
            Some("OPPO"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(CPH[0-9]{4}|P[A-Z]{3}(?:00|10|20|30|40|50)|P[A-Z]{2}(?:110|120|130|210|220))\b",
            Some("OPPO"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(?:vivo|iQOO)[\s_-]+([A-Z0-9][A-Z0-9 +_-]{1,24})",
            Some("vivo"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(V(?:19|20|21|22|23|24|25)[0-9]{2}[A-Z]{1,2})\b",
            Some("vivo"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(?:MEIZU|Meizu)[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            Some("Meizu"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(M(?:381|391|461|481|181|191)[A-Z0-9]{1,2})\b",
            Some("Meizu"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(?:ZTE|Nubia)[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            Some("ZTE"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(NX7[0-9]{2}[A-Z]?)\b",
            Some("ZTE"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(SM-[A-Z][0-9]{3,4}[A-Z0-9]{0,3})\b",
            Some("Samsung"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\bSAMSUNG[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            Some("Samsung"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(Pixel(?:\s+[0-9a-zA-Z ]{1,16})?)\b",
            Some("Google"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"\b(XQ-[A-Z]{2}[0-9]{2}|Xperia\s+[A-Z0-9 ]{1,16})\b",
            Some("Sony"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (
            r"(?i)\b(moto\s+[a-z0-9 +_-]{1,20}|XT[0-9]{4}(?:-[0-9])?)\b",
            Some("Motorola"),
            Some("$1"),
            Some(DeviceKind::Smartphone),
        ),
        (r"Macintosh", Some("Apple"), None, Some(DeviceKind::Desktop)),
    ];
    defs.iter()
        .map(|(pattern, brand, model, device)| CompiledDeviceRule {
            regex: compile_static_regex(pattern),
            brand: brand.map(str::to_owned),
            model: model.map(str::to_owned),
            device: *device,
        })
        .collect()
}
