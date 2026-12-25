//! 内置国产手机品牌、海外主流机型及特殊终端（平板/电视/主机/穿戴设备）识别规则。

use super::{CompiledDeviceRule, compile_static_regex};
use crate::client_meta::device::DeviceKind;

type DeviceRuleDef = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<DeviceKind>,
);

const fn named_device(
    pattern: &'static str,
    brand: &'static str,
    model: &'static str,
    kind: DeviceKind,
) -> DeviceRuleDef {
    (pattern, Some(brand), Some(model), Some(kind))
}

const fn phone_model(pattern: &'static str, brand: &'static str) -> DeviceRuleDef {
    named_device(pattern, brand, "$1", DeviceKind::Smartphone)
}

const fn tablet_model(pattern: &'static str, brand: &'static str) -> DeviceRuleDef {
    named_device(pattern, brand, "$1", DeviceKind::Tablet)
}

pub(super) fn compile_devices() -> Vec<CompiledDeviceRule> {
    const RULES: &[DeviceRuleDef] = &[
        named_device(r"(?i)AppleTV", "Apple", "Apple TV", DeviceKind::Tv),
        named_device(
            r"(?i)PlayStation\s*(\d)",
            "Sony",
            "PlayStation $1",
            DeviceKind::Console,
        ),
        named_device(r"(?i)\bXbox\b", "Microsoft", "Xbox", DeviceKind::Console),
        named_device(
            r"(?i)Nintendo Switch",
            "Nintendo",
            "Switch",
            DeviceKind::Console,
        ),
        named_device(
            r"(?i)Apple Watch|Watch\d+,\d+",
            "Apple",
            "Apple Watch",
            DeviceKind::Wearable,
        ),
        (r"(?i)Wear OS", None, None, Some(DeviceKind::Wearable)),
        (
            r"(?i)SMART-TV|SmartTV|GoogleTV|BRAVIA|AFT[A-Z0-9]+|MIBOX",
            None,
            None,
            Some(DeviceKind::Tv),
        ),
        named_device(r"\biPad\b", "Apple", "iPad", DeviceKind::Tablet),
        named_device(r"\biPhone\b", "Apple", "iPhone", DeviceKind::Smartphone),
        named_device(r"\biPod\b", "Apple", "iPod", DeviceKind::Smartphone),
        tablet_model(r"(?i)\b(MatePad[^;)]*)", "Huawei"),
        tablet_model(r"(?i)\b(MagicPad[^;)]*)", "Honor"),
        tablet_model(r"(?i)\b(?:Xiaomi|Mi)\s*(Pad[^;)]*)", "Xiaomi"),
        tablet_model(r"(?i)\b(OPPO\s*Pad[^;)]*)", "OPPO"),
        tablet_model(r"(?i)\b(vivo\s*Pad[^;)]*)", "vivo"),
        tablet_model(r"\b(SM-(?:T|X)[0-9A-Z]+)\b", "Samsung"),
        tablet_model(r"\b(Pixel Tablet)\b", "Google"),
        phone_model(r"(?i)\bHONOR[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,24})", "Honor"),
        phone_model(
            r"\b((?:PGT|BVL|ELP|VER|REA|FNE|NTH|LGE|RMO|MGI|ANY|BLK|ALI|LGN|SDY)-[A-Z0-9]{2,6})\b",
            "Honor",
        ),
        phone_model(r"(?i)\bHUAWEI[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,24})", "Huawei"),
        phone_model(
            r"\b((?:NOH|ANA|ELS|OCE|TAS|LIO|VOG|ELE|ALN|BRA|ALT|JAD|CET|BAL|DCO|LNA|MNA|HBN|GRL|PLA|ABR|FOA|MGA|NAM|NCO|VLI|LYA|EVR|CLT|EML)-[A-Z0-9]{2,6})\b",
            "Huawei",
        ),
        phone_model(
            r"(?i)\b(?:OnePlus|ONEPLUS)[\s_-]*([A-Z0-9][A-Z0-9 _-]{1,24})",
            "OnePlus",
        ),
        phone_model(
            r"\b((?:PHB110|PJD110|PJZ110|PGP110|PHP110|PHK110|PKR110|PJA110|NE221[0-9]|LE21[0-9]{2}|KB200[0-9]|IN20[0-9]{2}|GM19[0-9]{2}|HD19[0-9]{2}))\b",
            "OnePlus",
        ),
        phone_model(r"(?i)\b(Redmi(?:\s+[A-Z0-9][A-Z0-9 +_-]{0,20})?)", "Redmi"),
        phone_model(
            r"\b(22021211RC|22041216C|22101316C|23049RAD8C|23078RKD5C|23113RKC6C|23117RK66C|24069RA21C|24117RK2CC|M2012K11AC)\b",
            "Redmi",
        ),
        phone_model(r"(?i)\bXiaomi[\s_-]+([A-Z0-9][A-Z0-9 +_-]{1,24})", "Xiaomi"),
        phone_model(
            r"\b(Mi\s+[0-9A-Z][0-9A-Za-z +_-]{0,18}|MIX\s*[0-9A-Za-z +_-]{1,16})",
            "Xiaomi",
        ),
        phone_model(
            r"\b((?:M20|M21|210|220|221|230|231|240|241|250)[0-9A-Z]{4,7}[A-Z])\b",
            "Xiaomi",
        ),
        phone_model(r"(?i)\brealme[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})", "Realme"),
        phone_model(r"\b(RMX[0-9]{4}[A-Z0-9]{0,2})\b", "Realme"),
        phone_model(r"(?i)\bOPPO[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,24})", "OPPO"),
        phone_model(
            r"\b(CPH[0-9]{4}|P[A-Z]{3}(?:00|10|20|30|40|50)|P[A-Z]{2}(?:110|120|130|210|220))\b",
            "OPPO",
        ),
        phone_model(
            r"(?i)\b(?:vivo|iQOO)[\s_-]+([A-Z0-9][A-Z0-9 +_-]{1,24})",
            "vivo",
        ),
        phone_model(r"\b(V(?:19|20|21|22|23|24|25)[0-9]{2}[A-Z]{1,2})\b", "vivo"),
        phone_model(
            r"(?i)\b(?:MEIZU|Meizu)[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            "Meizu",
        ),
        phone_model(r"\b(M(?:381|391|461|481|181|191)[A-Z0-9]{1,2})\b", "Meizu"),
        phone_model(
            r"(?i)\b(?:ZTE|Nubia)[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            "ZTE",
        ),
        phone_model(r"\b(NX7[0-9]{2}[A-Z]?)\b", "ZTE"),
        phone_model(r"\b(SM-[A-Z][0-9]{3,4}[A-Z0-9]{0,3})\b", "Samsung"),
        phone_model(
            r"(?i)\bSAMSUNG[\s_-]+([A-Z0-9][A-Z0-9 _-]{1,20})",
            "Samsung",
        ),
        phone_model(r"\b(Pixel(?:\s+[0-9a-zA-Z ]{1,16})?)\b", "Google"),
        phone_model(
            r"\b(XQ-[A-Z]{2}[0-9]{2}|Xperia\s+[A-Z0-9 ]{1,16})\b",
            "Sony",
        ),
        phone_model(
            r"(?i)\b(moto\s+[a-z0-9 +_-]{1,20}|XT[0-9]{4}(?:-[0-9])?)\b",
            "Motorola",
        ),
        (r"Macintosh", Some("Apple"), None, Some(DeviceKind::Desktop)),
    ];
    RULES
        .iter()
        .map(|(pattern, brand, model, device)| CompiledDeviceRule {
            regex: compile_static_regex(pattern),
            brand: brand.map(str::to_owned),
            model: model.map(str::to_owned),
            device: *device,
        })
        .collect()
}
