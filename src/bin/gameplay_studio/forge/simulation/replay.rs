//! Portable reproductions contain only validated open parameters and public
//! Studio orders. No serialized engine state, native commands or external paths.
use super::*;

impl Room {
    fn expectation(&self) -> Value {
        let state = self.status();
        json!({"frame":self.frame,"ended":self.ended,"tick":state["tick"],
            "mapDigest":self.recipe.map_digest,"seed":self.recipe.seed,"recording":self.record,
            "stateHash":state["hash"],"eventHash":state["eventHash"],"events":self.seen,
            "score":state["score"],"profile":state["profile"]})
    }

    pub(super) fn record_inputs(&self) -> Result<Value> {
        ensure!(
            self.failed.is_none() && self.omitted == 0,
            "cannot record a failed simulation or incomplete event stream"
        );
        let mut setup = self.recipe.setup.clone();
        setup["base"] = json!(&self.recipe.revision);
        let inputs = self
            .commands
            .iter()
            .map(|(frame, orders)| json!({"frame":frame,"orders":orders.as_ref()}))
            .collect::<Vec<_>>();
        let capture =
            json!({"version":1,"setup":setup,"inputs":inputs,"expected":self.expectation()});
        ensure!(
            serde_json::to_vec(&capture)?.len() + 4096 < transport::LIMIT_BYTES as usize,
            "record exceeds the replay request limit"
        );
        Ok(capture)
    }

    pub(super) fn replay_inputs(ws: &Workspace, data: &Path, record: &Value) -> Result<Self> {
        object(record, "version setup inputs expected")?;
        ensure!(record["version"] == 1, "unsupported simulation recording");
        let setup = &record["setup"];
        object(setup, "base scenario? map? seed? draft? trace?")?;
        let expected = &record["expected"];
        let end = number(expected, "frame", 0, MAX_FRAMES.into(), 0)? as u32;
        let ending = expected["ended"]
            .as_bool()
            .context("missing terminal flag")?;
        let steps = end + u32::from(ending);
        ensure!(steps <= MAX_FRAMES, "recording exceeds frame budget");
        let mut inputs = BTreeMap::new();
        let mut previous = 0;
        let mut count = 0;
        for entry in record["inputs"]
            .as_array()
            .context("expected input array")?
        {
            object(entry, "frame orders")?;
            let frame = number(entry, "frame", 1, steps.into(), 0)? as u32;
            let orders = entry["orders"].as_array().context("expected orders")?;
            count += orders.len();
            ensure!(
                frame > previous && (1..=32).contains(&orders.len()) && count <= MAX_INPUTS,
                "invalid frame order or input count"
            );
            inputs.insert(frame, orders.as_slice());
            previous = frame;
        }
        let mut room = Self::open(ws, data, setup)?;
        ensure!(
            expected["mapDigest"] == room.recipe.map_digest
                && expected["seed"] == room.recipe.seed
                && expected["recording"] == room.record,
            "conflict: different map, seed or trace settings"
        );
        for tick in 1..=steps {
            ensure!(!room.ended, "simulation ended before replay frame {tick}");
            let orders = inputs.get(&tick).copied().unwrap_or_default();
            room.run(1, orders)
                .with_context(|| format!("replay frame {tick}"))?;
        }
        let outcome = room.expectation();
        ensure!(
            room.omitted == 0 && &outcome == expected,
            "replay mismatch at frame {} (state {}, events {})",
            room.frame,
            outcome["stateHash"],
            outcome["eventHash"]
        );
        transaction::snapshot(ws, &room.recipe.revision)?;
        Ok(room)
    }
}
