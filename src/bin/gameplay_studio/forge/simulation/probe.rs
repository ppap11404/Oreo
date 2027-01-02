//! Private, bounded telemetry for a paused offline room. This is deliberately
//! outside Simulation and outside the event digest used by replay verification.
use super::*;
use vera20k_core::sim::world::{FrameObserver, ObservedDamage, ReceivedDamage};

mod rules;

const ROWS: usize = 8192;
const BYTES: usize = 4 * 1024 * 1024;
const MAX_VIEW: usize = 256;
const PER_FRAME: usize = 1024;

#[derive(Default)]
pub(super) struct Capture {
    pub events: Vec<ObservedEvent>,
    pub skipped: u64,
    hits: VecDeque<(usize, Value)>,
    omitted: u64,
    pending: bool,
}

fn received(d: ReceivedDamage<'_>) -> Value {
    let mut row = json!(d);
    row["healthAfter"] = Value::Null;
    row["applied"] = Value::Null;
    row["writeObserved"] = json!(false);
    row
}

impl FrameObserver for Capture {
    fn event(&mut self, e: ObservedEvent) {
        if self.events.len() < PER_FRAME {
            self.events.push(e);
        } else {
            self.skipped += 1;
        }
    }

    fn damage(&mut self, phase: ObservedDamage<'_>) {
        match phase {
            ObservedDamage::Detonated(d) => {
                if self.hits.len() < PER_FRAME {
                    self.hits.push_back((self.events.len(), json!(d)));
                } else {
                    self.omitted += 1;
                }
            }
            ObservedDamage::Received(d) => {
                self.pending = self.hits.len() < PER_FRAME;
                if self.pending {
                    self.hits.push_back((self.events.len(), received(d)));
                } else {
                    self.omitted += 1;
                }
            }
            ObservedDamage::Decided {
                target,
                before_scripts,
                script_answer,
                before_cap,
            } => {
                if let Some(v) = self.last(target) {
                    v["beforeScripts"] = json!(before_scripts);
                    v["takeDamageAnswer"] = json!(script_answer);
                    v["beforeHealthCap"] = json!(before_cap);
                }
            }
            ObservedDamage::Written {
                target,
                health,
                overkill_percent,
            } => {
                if let Some(v) = self.last(target) {
                    v["healthAfter"] = json!(health);
                    v["writeObserved"] = json!(true);
                    v["applied"] = json!(v["healthBefore"].as_i64().map(|n| n - i64::from(health)));
                    v["overkillPercent"] = json!(overkill_percent);
                }
                self.pending = false;
            }
        }
    }
}

impl Capture {
    fn last(&mut self, target: u64) -> Option<&mut Value> {
        if self.pending
            && let Some((_, v)) = self.hits.back_mut()
            && v["kind"] == "damage"
            && v["subject"] == target
        {
            return Some(v);
        }
        self.omitted += 1;
        None
    }
}

/// Stored in compact form so byte limits do not depend on arbitrary numbers
/// of fields or the allocator's per-Value cost.
struct Row {
    frame: u32,
    body: Box<[u8]>,
}

#[derive(Default)]
pub(super) struct History {
    rows: VecDeque<Row>,
    bytes: usize,
    serial: u64,
    lost: u64,
    omitted: u64,
    clock: Value,
    published: BTreeMap<String, i64>,
    view_limited: bool,
}

impl History {
    fn push(&mut self, mut v: Value) {
        self.serial += 1;
        v["sequence"] = json!(self.serial);
        v["clock"] = self.clock.clone();
        let Ok(body) = serde_json::to_vec(&v) else {
            self.omitted += 1;
            return;
        };
        if body.len() > 128 * 1024 {
            self.omitted += 1;
            return;
        }
        while self.rows.len() >= ROWS || self.bytes + body.len() > BYTES {
            let Some(first) = self.rows.pop_front() else {
                break;
            };
            self.bytes -= first.body.len();
            self.lost += 1;
        }
        self.bytes += body.len();
        self.rows.push_back(Row {
            frame: self.clock["frame"].as_u64().unwrap_or(0) as u32,
            body: body.into_boxed_slice(),
        });
    }

    pub(super) fn begin(
        &mut self,
        scene: &HeadlessScenario,
        frame: u32,
        ended: bool,
        orders: &[Value],
        receipt: &[Value],
    ) {
        let session = scene.sim().session();
        self.clock = json!({"frame":frame,"tick":session.tick(),"binaryFrame":session.binary_frame(),
            "visit":frame+u32::from(ended),"committed":!ended});
        for (index, command) in orders.iter().enumerate() {
            self.push(json!({"kind":"order","order":command,"receipt":receipt.get(index)}));
        }
        if ended {
            self.push(json!({"kind":"terminal","score":scene.sim().terminal_score_snapshot()}));
        }
    }

    pub(super) fn published(&mut self, scene: &HeadlessScenario) {
        let Some(view) = scene.sim().ext_modules().gameplay_view() else {
            return;
        };
        let mut changes = serde_json::Map::new();
        let mut iter = view.fields(0);
        for (name, value) in iter.by_ref().take(MAX_VIEW) {
            let prior = self.published.get(name).copied();
            if prior != Some(value) {
                changes.insert(name.to_owned(), json!([prior, value]));
            }
        }
        let limited = iter.next().is_some();
        self.view_limited |= limited;
        for (name, value) in &self.published {
            // Truncation or a new sort order is not a field deletion.
            if view.get(0, name).is_none() {
                changes.insert(name.clone(), json!([value, null]));
            }
        }
        if !changes.is_empty() {
            self.published = view
                .fields(0)
                .take(MAX_VIEW)
                .map(|(k, v)| (k.to_owned(), v))
                .collect();
            self.push(json!({"kind":"view","scope":0,"changes":changes,"limited":limited}));
        }
    }
}

fn related(row: &Value, entity: u64, cell: Option<&Value>) -> bool {
    let cmd = &row["order"];
    if entity > 0
        && row["subject"] != entity
        && row["other"] != entity
        && row["projectile"] != entity
        && cmd["actor"] != entity
        && cmd["target"] != entity
        && !cmd["actors"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| *v == entity))
    {
        return false;
    }
    cell.is_none_or(|q| row["cell"] == *q || cmd["cell"] == *q)
}

impl Room {
    pub(super) fn record_events(&mut self, mut capture: Capture, orders: &[Value]) {
        self.history
            .begin(&self.world, self.frame, self.ended, orders, &self.receipt);
        self.history.omitted += capture.omitted;
        for (i, e) in capture.events.into_iter().enumerate() {
            while let Some((_, v)) = capture.hits.pop_front_if(|(n, _)| *n <= i) {
                self.history.push(v);
            }
            self.raw_event(event(&self.world, self.frame, e));
        }
        for (_, v) in capture.hits {
            self.history.push(v);
        }
    }
    pub(super) fn history_event(&mut self, event: &Value) {
        let mut copy = event.clone();
        copy["eventOrdinal"] = json!(self.seen);
        self.history.push(copy);
    }
    pub(in super::super) fn provenance_trace(&self, p: &Value) -> Result<Value> {
        ensure!(
            self.record,
            "simulation opened with trace=false, no observations recorded"
        );
        let entity = number(p, "entity", 1, (1 << 46) - 1, 1)?;
        let entity = if p.get("entity").is_some() { entity } else { 0 };
        if let Some(v) = p.get("cell") {
            position(v)?;
        }
        let kind = p
            .get("kind")
            .map(|_| field(p, "kind"))
            .transpose()?
            .map(event_filter);
        let limit = number(p, "limit", 1, 256, 64)? as usize;
        let mut from = number(p, "from", 0, MAX_FRAMES.into(), 0)?;
        let mut through = number(p, "through", 0, MAX_FRAMES.into(), self.frame.into())?;
        if p.get("frame").is_some() {
            ensure!(
                p.get("from").is_none() && p.get("through").is_none(),
                "choose frame or from/through"
            );
            from = number(p, "frame", 0, MAX_FRAMES.into(), 0)?;
            through = from;
        }
        ensure!(
            from <= through && through <= u64::from(self.frame),
            "unobserved frame range"
        );
        let mut bytes = 0;
        let mut matches = Vec::new();
        let mut limited = false;
        for row in self
            .history
            .rows
            .iter()
            .rev()
            .filter(|row| (from..=through).contains(&u64::from(row.frame)))
        {
            let v: Value = serde_json::from_slice(&row.body)?;
            if kind.is_some_and(|s| v["kind"] != s) || !related(&v, entity, p.get("cell")) {
                continue;
            }
            bytes += row.body.len();
            if matches.len() == limit || bytes > 512 * 1024 {
                limited = true;
                break;
            }
            matches.push(v);
        }
        matches.reverse();
        Ok(
            json!({"source":"sim","revision":self.recipe.revision,"map":self.recipe.map,
            "mapDigest":self.recipe.map_digest,"seed":self.recipe.seed,"plugins":self.recipe.slots,
            "draft":self.recipe.setup.get("draft").is_some(),"roomFrame":self.frame,"ended":self.ended,
            "from":from,"through":through,"records":matches,"limited":limited,
            "earliestRetainedFrame":self.history.rows.front().map(|r|r.frame),
            "evicted":self.history.lost,"omitted":self.history.omitted + self.omitted,
            "viewLimited":self.history.view_limited,"scope":"receiver, observed module events, SDK log, global view and issued orders",
            "join":"Order-to-receipt by issue index. Shared visit, entity or cell is temporal context only. No inferred weapon or command causation."}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provenance_related_limits_targets_and_coordinates() {
        let command = json!({"kind":"order","order":{"actors":[3,5],"cell":[2,4]}});
        assert!(related(&command, 5, Some(&json!([2, 4]))));
        assert!(!related(&command, 3, Some(&json!([2, 5]))));
        assert!(!related(&command, 2, None));
        assert!(related(&json!({"subject":6,"other":3}), 3, None));
    }

    #[test]
    fn provenance_history_has_a_hard_budget() {
        let mut log = History {
            clock: json!({"frame":19}),
            ..Default::default()
        };
        for k in 0..128 {
            log.push(json!({"text":"x".repeat(40960),"k":k}));
        }
        assert!(log.bytes <= BYTES && log.lost > 0);
        let last: Value = serde_json::from_slice(&log.rows.back().unwrap().body).unwrap();
        assert_eq!(last["k"], 127);
        assert_eq!(last["clock"]["frame"], 19);
    }
}
