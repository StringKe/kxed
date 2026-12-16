//! 发货单与物流事件的种子数据：金额用 USD 最小单位（分），空值用 JSON null，覆盖列表、详情与子表需要的各种形状。

use kxed::serde_json::{json, Value};

pub(super) const STATUSES: [(&str, &str); 5] = [
    ("pending", "Pending"),
    ("in_transit", "In transit"),
    ("delivered", "Delivered"),
    ("delayed", "Delayed"),
    ("returned", "Returned"),
];

pub(super) const CARRIERS: [&str; 3] = ["Northwind Freight", "Harbor Express", "Summit Parcel"];

/// 发货单在种子里的条数，新建的记录从下一个 id 开始。
pub(super) const SEEDED: u64 = 10;

#[allow(clippy::too_many_arguments)]
fn shipment(
    id: u64,
    customer: &str,
    destination: &str,
    carrier: &str,
    status: &str,
    cost: i64,
    declared: i64,
    shipped_on: Option<&str>,
    signed_by: Option<&str>,
) -> Value {
    json!({
        "id": id,
        "reference": format!("SHP-{}", 2040 + id),
        "customer": customer,
        "destination": destination,
        "carrier": carrier,
        "status": status,
        "tracking_no": format!("TRK{:09}", 480_000_000 + id * 7919),
        "weight_kg": 2 + id * 3,
        "shipping_cost": cost,
        "declared_value": declared,
        "shipped_on": shipped_on,
        "signed_by": signed_by,
        "insured": id.is_multiple_of(2),
        "notes": if id.is_multiple_of(3) { Value::Null } else {
            json!("Fragile contents, keep upright. Deliver to the loading dock at the rear of the building between 08:00 and 16:00 on weekdays only.")
        },
    })
}

pub(super) fn shipments() -> Vec<Value> {
    vec![
        shipment(
            1,
            "Alder Hardware Supply",
            "1200 Industrial Parkway, Building C, Receiving Dock 4, Columbus, OH 43215",
            "Northwind Freight",
            "in_transit",
            18_450,
            1_250_000,
            Some("2026-03-02"),
            None,
        ),
        shipment(
            2,
            "Birchwood Clinics",
            "88 Harbor Street, Suite 300, Portland, ME 04101",
            "Harbor Express",
            "delivered",
            6_200,
            340_000,
            Some("2026-02-27"),
            Some("M. Okafor"),
        ),
        shipment(
            3,
            "Cedar Lane Books",
            "14 Mill Road, Burlington, VT 05401",
            "Summit Parcel",
            "pending",
            2_150,
            45_000,
            None,
            None,
        ),
        shipment(
            4,
            "Dunmore Textiles",
            "9 Weaver's Row, Unit 12, Asheville, NC 28801",
            "Northwind Freight",
            "delayed",
            24_900,
            2_100_000,
            Some("2026-02-25"),
            None,
        ),
        shipment(
            5,
            "Elm Street Bakery",
            "301 Elm Street, Madison, WI 53703",
            "Harbor Express",
            "delivered",
            1_890,
            22_000,
            Some("2026-02-20"),
            Some("J. Lindqvist"),
        ),
        shipment(
            6,
            "Fairview Labs",
            "5 Research Drive, Cambridge, MA 02142",
            "Summit Parcel",
            "returned",
            7_340,
            880_000,
            Some("2026-02-18"),
            None,
        ),
        shipment(
            7,
            "Granite Outfitters",
            "770 Ridge Avenue, Boulder, CO 80302",
            "Northwind Freight",
            "in_transit",
            12_600,
            560_000,
            Some("2026-03-01"),
            None,
        ),
        shipment(
            8,
            "Hollis Garden Centre",
            "42 Orchard Lane, Ithaca, NY 14850",
            "Harbor Express",
            "pending",
            3_975,
            96_000,
            None,
            None,
        ),
        shipment(
            9,
            "Ivory Coast Coffee Co.",
            "2100 Wharf Street, Savannah, GA 31401",
            "Summit Parcel",
            "delivered",
            5_480,
            410_000,
            Some("2026-02-12"),
            Some("R. Delacroix"),
        ),
        shipment(
            10,
            "Juniper Print Works",
            "615 Foundry Street, Pittsburgh, PA 15222",
            "Northwind Freight",
            "in_transit",
            9_125,
            275_000,
            Some("2026-03-03"),
            None,
        ),
    ]
}

const EVENTS: [(&str, &str); 7] = [
    ("Label created", "Origin facility"),
    ("Picked up by carrier", "Origin facility"),
    ("Departed regional hub", "Regional hub"),
    ("Arrived at sorting center", "Sorting center"),
    ("Customs documents received", "Sorting center"),
    ("Out for delivery", "Destination depot"),
    ("Delivery attempted", "Destination depot"),
];

/// 第 1 号发货单有 14 条事件，足够翻两页；其余各 3 条。
pub(super) fn events() -> Vec<Value> {
    let mut rows = Vec::new();
    for shipment in 1..=SEEDED {
        let count: u64 = if shipment == 1 { 14 } else { 3 };
        for step in 0..count {
            let (label, place) = EVENTS[(step as usize) % EVENTS.len()];
            rows.push(json!({
                "id": shipment * 100 + step,
                "shipment": shipment,
                "occurred_at": format!("2026-03-{:02} {:02}:15", 1 + step / 4, 6 + (step % 4) * 4),
                "event": label,
                "location": place,
                "detail": if step % 4 == 2 { Value::Null } else { json!("Scan recorded by handheld terminal") },
            }));
        }
    }
    rows
}
