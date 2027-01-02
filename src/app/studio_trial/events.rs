//! Small rolling ledger in one private trial. The inline frame owns this
//! observer only until the ordinary advance returns. It is never inside saves,
//! replays, match state, RNG or the network command stream.
use super::Recorder;
use crate::sim::world::{FrameObserver, ObservedDamage, ObservedEvent, Simulation};
use serde_json::{Value, json};
use std::collections::VecDeque;

const RECORDS: usize = 256;
const FRAME_LIMIT: usize = 512;

#[derive(Default)]
pub(super) struct Evidence {
    rows: VecDeque<Value>,
    visit: u64,
    start: [u64; 2],
    skipped: u64,
    seen: u64,
    in_visit: usize,
}

impl Evidence {
    fn push(&mut self, mut row: Value) {
        self.in_visit += 1;
        self.seen += 1;
        row["sequence"] = json!(self.seen);
        row["visit"] = json!(self.visit);
        row["startTick"] = json!(self.start[0]);
        row["startBinaryFrame"] = json!(self.start[1]);
        if self.rows.len() >= RECORDS {
            self.rows.pop_front();
        }
        self.rows.push_back(row);
    }
    fn full(&mut self) -> bool {
        if self.in_visit >= FRAME_LIMIT {
            self.skipped += 1;
            return true;
        }
        false
    }
    pub(super) fn report(&self) -> Value {
        json!({"records":self.rows,"lastVisit":self.visit,
            "evicted":self.seen-self.rows.len() as u64,"omitted":self.skipped,
            "scope":"Inline offline visits preceding this render. Start clocks precede the visit; receiver clocks are measured inside it."})
    }
}

impl FrameObserver for Evidence {
    fn event(&mut self, e: ObservedEvent) {
        if self.full() {
            return;
        }
        let kind = vera20k_wasm_ext::event_kind_name(e.kind).unwrap_or("Event");
        let mut row = json!({"kind":kind,"event":e.kind,"subject":e.subject,"other":e.other,
            "value":e.value,"value2":e.value2,"id":e.id,"cell":e.cell,
            "weaponIndex":e.weapon,"warheadIndex":if matches!(kind,"TakeDamage"|"FatalDamage"){e.id}else{e.warhead},
            "projectile":e.projectile});
        crate::sim::gameplay_sdk::notifications::add_observed_fields(&mut row, &e);
        self.push(row);
    }
    fn damage(&mut self, phase: ObservedDamage<'_>) {
        if self.full() {
            return;
        }
        self.push(match phase {
            ObservedDamage::Detonated(d) => json!(d),
            ObservedDamage::Received(d) => json!(d),
            ObservedDamage::Decided{target,before_scripts,script_answer,before_cap}=>
                json!({"kind":"decision","subject":target,"beforeScripts":before_scripts,
                    "takeDamageAnswer":script_answer,"beforeHealthCap":before_cap}),
            ObservedDamage::Written{target,health,overkill_percent}=>
                json!({"kind":"health","subject":target,"healthAfter":health,"overkillPercent":overkill_percent})
        });
    }
}

impl Recorder {
    pub(in crate::app) fn visit(&mut self, sim: &Simulation) -> Option<&mut dyn FrameObserver> {
        let run = self
            .0
            .as_mut()
            .filter(|r| r.visual && !r.captures.is_empty())?;
        let trace = &mut run.events;
        trace.start = [
            sim.session().tick(),
            u64::from(sim.session().binary_frame()),
        ];
        trace.visit += 1;
        trace.in_visit = 0;
        Some(trace)
    }
}

pub(super) fn controls(receipt: &Value) -> Value {
    let mut entries = receipt["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .take(32)
        .map(|row| {
            json!({"frame":row["frame"],"observed":row["observed"],"op":row["op"],
            "widget":row["widget"],"sent":row["sent"],"passed":row["passed"],"error":row["error"]})
        })
        .collect::<Vec<_>>();
    entries.reverse();
    json!(entries)
}
