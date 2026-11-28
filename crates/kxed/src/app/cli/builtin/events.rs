use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::event::{DurableOnName, EventCodecRegistration, EventOn, OnDelivery};
use std::collections::BTreeMap;

kxed_core::command_group!("event", "List declared events and their subscribers");

#[derive(Command)]
#[command(
    name = "event list",
    offline,
    about = "List the events this binary declares and their subscribers",
    long_about = "An event without subscribers still gets a row, with an empty subscriber."
)]
pub(crate) struct EventList {}

impl Command for EventList {
    async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
        Ok(event_table().into())
    }
}

fn event_table() -> Table {
    let sources: BTreeMap<&str, &str> = inventory::iter::<EventCodecRegistration>
        .into_iter()
        .map(|codec| (codec.name, codec.source))
        .collect();
    let mut subscribers: BTreeMap<&str, Vec<&EventOn>> =
        sources.keys().map(|name| (*name, Vec::new())).collect();
    for on in inventory::iter::<EventOn> {
        subscribers.entry(on.event).or_default().push(on);
    }
    let mut table = Table::new(["event", "subscriber", "delivery", "durable_name", "source"])
        .empty("No events.");
    for (event, ons) in subscribers {
        let source = Cell::opt(sources.get(event).copied());
        if ons.is_empty() {
            table.push([
                Cell::from(event),
                Cell::Null,
                Cell::Null,
                Cell::Null,
                source,
            ]);
            continue;
        }
        let mut rows: Vec<[Cell; 5]> = ons
            .into_iter()
            .map(|on| {
                let (subscriber, durable_name) = match on.delivery {
                    OnDelivery::Durable => (durable_source(on.handler), Cell::from(on.handler)),
                    OnDelivery::Once | OnDelivery::EveryProcess => (on.handler, Cell::Null),
                };
                [
                    Cell::from(event),
                    Cell::from(subscriber),
                    Cell::from(delivery_name(on.delivery)),
                    durable_name,
                    source.clone(),
                ]
            })
            .collect();
        rows.sort_by_key(|row| row[1].text());
        for row in rows {
            table.push(row);
        }
    }
    table
}

/// durable 订阅的 `handler` 是持久名字，声明处路径在 `DurableOnName` 里。
fn durable_source(handler: &'static str) -> &'static str {
    inventory::iter::<DurableOnName>
        .into_iter()
        .find(|name| name.handler == handler)
        .map_or(handler, |name| name.source)
}

fn delivery_name(delivery: OnDelivery) -> &'static str {
    match delivery {
        OnDelivery::Once => "once",
        OnDelivery::EveryProcess => "every_process",
        OnDelivery::Durable => "durable",
    }
}
