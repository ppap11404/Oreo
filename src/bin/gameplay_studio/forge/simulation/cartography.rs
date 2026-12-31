//! Read-only field trials of the exact map bytes on the target mod.
//! All mutations travel through Room::run (player preflight, production
//! strip and ordinary simulation frames). No props spawned by this module,
//! no terrain pokes, no debugger wounds and no changes to the paused room.
use super::*;
use serde::Deserialize;
use vera20k_core::{
    map::entities::EntityCategory,
    rules::terrain_rules::LandType,
    sim::{game_entity::GameEntity, intern::InternedId, production},
};

mod economy;
mod movement;
type Cell = [u16; 2];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scout {
    unit: String,
    from: Option<Cell>,
    to: Cell,
}

// Optional reconnaissance trained on-site, separate from moving an
// existing map unit before deploying the construction yard.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Survey {
    facility: String,
    unit: String,
    to: Cell,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum TrialKind {
    Move {
        unit: Option<String>,
        from: Option<Cell>,
        to: Cell,
    },
    Mine {
        near: Option<Cell>,
        ore: Option<Cell>,
    },
    Shipyard {
        near: Option<Cell>,
        to: Cell,
        ship: Option<String>,
        scout: Option<Scout>,
        survey: Option<Survey>,
    },
    Bridge {
        unit: Option<String>,
        from: Option<Cell>,
        to: Cell,
        at: Cell,
        gun: String,
        #[serde(rename = "gunAt")]
        gun_at: Option<Cell>,
        mobilize: Option<Vec<String>>,
    },
}

#[derive(Clone, Copy)]
struct Side {
    country: &'static str,
    mcv: &'static str,
    base: &'static str,
    power: &'static str,
    processor: &'static str,
    miner: Option<&'static str>,
    yard: &'static str,
    ship: &'static str,
}

const SIDES: [Side; 3] = [
    Side {
        country: "America",
        mcv: "AMCV",
        base: "GACNST",
        power: "GAPOWR",
        processor: "GAREFN",
        miner: Some("CMIN"),
        yard: "GAYARD",
        ship: "DEST",
    },
    Side {
        country: "Russia",
        mcv: "SMCV",
        base: "NACNST",
        power: "NAPOWR",
        processor: "NAREFN",
        miner: Some("HARV"),
        yard: "NAYARD",
        ship: "SUB",
    },
    Side {
        country: "Yuri",
        mcv: "PCV",
        base: "YACNST",
        power: "YAPOWR",
        processor: "YAREFN",
        miner: None,
        yard: "YAYARD",
        ship: "BSUB",
    },
];

struct Case {
    start: u8,
    frames: u32,
    side: Side,
    trial: TrialKind,
}

impl Case {
    fn parse(row: &Value) -> Result<Self> {
        let mut v = row.clone();
        let start = number(row, "start", 0, 29, 0)? as u8;
        let frames = number(row, "frames", 1, 15_000, 6_000)? as u32;
        let country = match row.get("country") {
            Some(_) => field(row, "country")?,
            None => "America",
        };
        let side = SIDES
            .iter()
            .find(|s| s.country.eq_ignore_ascii_case(country))
            .copied()
            .context("country must be America, Russia or Yuri")?;
        let args = v.as_object_mut().context("expected a check object")?;
        for k in ["country", "start", "frames"] {
            args.remove(k);
        }
        for key in ["gun", "ship", "unit"] {
            if v.get(key).is_some() {
                content::ident(field(&v, key)?)?;
            }
        }
        for key in ["to", "from", "at", "gunAt", "near", "ore"] {
            if let Some(c) = v.get(key) {
                position(c).with_context(|| format!("invalid {key}"))?;
            }
        }
        let trial: TrialKind = serde_json::from_value(v)?;
        if let TrialKind::Shipyard { scout: Some(s), .. } = &trial {
            content::ident(&s.unit)?;
            ensure!(
                s.to.iter()
                    .chain(s.from.iter().flatten())
                    .all(|&n| n < 4096),
                "invalid scout cells"
            );
        }
        if let TrialKind::Shipyard {
            survey: Some(s), ..
        } = &trial
        {
            content::ident(&s.facility)?;
            content::ident(&s.unit)?;
            ensure!(s.to.iter().all(|&n| n < 4096), "invalid survey cell");
        }
        if let TrialKind::Bridge {
            mobilize: Some(build),
            from,
            gun_at,
            unit,
            ..
        } = &trial
        {
            ensure!(
                (1..=6).contains(&build.len())
                    && from.is_some()
                    && gun_at.is_some()
                    && unit.is_some(),
                "mobilize requires 1..6 prerequisite buildings and explicit unit, from and gunAt"
            );
            for id in build {
                content::ident(id)?;
            }
        }
        ensure!(
            !matches!(trial, TrialKind::Mine { .. }) || side.miner.is_some(),
            "mine needs a truck-based refinery (America or Russia). Yuri uses slaves"
        );
        Ok(Self {
            start,
            frames,
            side,
            trial,
        })
    }
}

fn flag(p: &Value, key: &str) -> Result<bool> {
    match p.get(key) {
        Some(v) => v
            .as_bool()
            .with_context(|| format!("{key} must be boolean")),
        None => Ok(false),
    }
}

pub(in super::super) fn playability(
    ws: &Workspace,
    data: Option<&Path>,
    p: &Value,
) -> Result<Value> {
    let checks = p["checks"].as_array().context("expected checks")?;
    ensure!((1..=16).contains(&checks.len()), "provide 1..16 checks");
    let cases = checks
        .iter()
        .enumerate()
        .map(|(i, q)| Case::parse(q).with_context(|| format!("checks[{i}]")))
        .collect::<Result<Vec<_>>>()?;
    let seed = number(p, "seed", 1, i32::MAX as u64, 487)?;
    let verify = flag(p, "verifyReplay")?;
    let include = flag(p, "includeReplay")?;
    let budget = cases.iter().map(|q| q.frames).sum::<u32>();
    ensure!(
        budget <= 96_000,
        "reduce checks or frames to at most 96000 total"
    );
    let map = field(p, "map")?;
    let revision = content::Image::read(ws)?.revision();
    if p.get("base").is_some() {
        ensure!(field(p, "base")? == revision, "conflict: changed project");
    }
    let bytes = ws.map_bytes(map)?;
    ensure!(bytes.len() <= 8 << 20, "map exceeds 8 MiB");
    let digest = sha256_hex(&bytes);
    if p.get("expected").is_some() {
        ensure!(field(p, "expected")? == digest, "conflict: changed map");
    }
    // Room preflights each requested start against the actual expanded map.
    // A raw byte check here would reject valid includes and wrapped maps.
    let data = data_dir(ws, data)?;
    let mut results = vec![];
    for (i, c) in cases.iter().enumerate() {
        ws.task.progress("map.playability", i, cases.len())?;
        let setup = json!({"map":map,"seed":seed,"trace":false,"base":revision,
            "battle":{"country":c.side.country,"opponent":if c.side.country=="Russia" {"America"}else{"Russia"},
                "start":c.start,"difficulty":"easy","fogOfWar":false,"shortGame":false,
                "superWeapons":false,"credits":10000,"techLevel":10,"unitCount":0}});
        let mut row = json!({"index":i,"check":checks[i],"country":c.side.country,"start":c.start,
            "frameLimit":c.frames,"ok":false,"stage":"open","replayVerified":false});
        let result = (|| -> Result<()> {
            let room = Room::open(ws, &data, &setup)?;
            ensure!(
                room.recipe.map_digest == digest,
                "conflict: changed map while loading"
            );
            let mut lab = Lab {
                room,
                side: c.side,
                limit: c.frames,
                stage: "initialize",
                shooter: None,
                log: vec![],
                evidence: json!({}),
            };
            let run = lab.perform(&c.trial);
            row["stage"] = json!(lab.stage);
            row["evidence"] = lab.evidence;
            row["commands"] = Value::Array(lab.log);
            row["frames"] = json!(lab.room.frame);
            row["hash"] = json!(format!("{:016x}", lab.room.world.sim().state_hash()));
            if lab.room.failed.is_none() && (verify || include) {
                let record = lab.room.record_inputs()?;
                if verify {
                    let stage = row["stage"].clone();
                    row["stage"] = json!("replay");
                    drop(lab.room);
                    Room::replay_inputs(ws, &data, &record)?;
                    row["replayVerified"] = json!(true);
                    row["stage"] = stage;
                }
                if include {
                    row["record"] = record;
                }
            }
            run
        })();
        match result {
            Ok(()) => {
                row["ok"] = json!(true);
                row["stage"] = json!("complete");
            }
            Err(e) => row["error"] = json!(format!("{e:#}")),
        };
        ws.task.check_cancel()?;
        results.push(row);
    }
    transaction::snapshot(ws, &revision)?;
    ensure!(
        sha256_hex(&ws.map_bytes(map)?) == digest,
        "conflict: map changed during trial"
    );
    let passed = results.iter().filter(|r| r["ok"] == true).count();
    Ok(
        json!({"ok":passed==results.len(),"passed":passed,"total":results.len(),"cases":results,
        "map":map,"mapDigest":digest,"revision":revision,"seed":seed,"saved":false,
        "scope":"Independent ordinary offline player commands and observations; one human versus Easy AI, initial shroud, persistent explored sight, no network or graphics."}),
    )
}

struct Lab {
    room: Room,
    side: Side,
    limit: u32,
    stage: &'static str,
    shooter: Option<movement::Shooter>,
    log: Vec<Value>,
    evidence: Value,
}

fn cell(e: &GameEntity) -> Cell {
    [e.position.rx(), e.position.ry()]
}

fn square_distance(a: Cell, b: Cell) -> u64 {
    u64::from(a[0].abs_diff(b[0])).pow(2) + u64::from(a[1].abs_diff(b[1])).pow(2)
}

impl Lab {
    fn perform(&mut self, case: &TrialKind) -> Result<()> {
        self.wait(2)?;
        match case {
            TrialKind::Mine { near, ore } => self.mine(*near, *ore),
            TrialKind::Shipyard {
                near,
                to,
                ship,
                scout,
                survey,
            } => {
                if let Some(s) = scout {
                    self.stage = "scout";
                    let id = self.actor(&s.unit, s.from)?;
                    self.ground(id)?;
                    self.travel(id, s.to, "scouting")?;
                }
                self.shipyard(
                    *near,
                    *to,
                    ship.as_deref().unwrap_or(self.side.ship),
                    survey.as_ref(),
                )
            }
            TrialKind::Move { unit, from, to } => {
                self.stage = "select";
                let id = self.actor(unit.as_deref().unwrap_or(self.side.mcv), *from)?;
                self.ground(id)?;
                self.stage = "move";
                self.travel(id, *to, "movement")?;
                Ok(())
            }
            TrialKind::Bridge {
                unit,
                from,
                to,
                at,
                gun,
                gun_at,
                mobilize,
            } => {
                self.stage = "select";
                let (id, fire) = if let Some(build) = mobilize {
                    self.mobilize(
                        build,
                        unit.as_deref().context("unit")?,
                        from.context("from")?,
                        gun,
                        gun_at.context("gunAt")?,
                    )?
                } else {
                    (
                        self.actor(unit.as_deref().unwrap_or(self.side.mcv), *from)?,
                        self.actor(gun, *gun_at)?,
                    )
                };
                self.ground(id)?;
                ensure!(fire != id, "choose a separate shooter");
                self.bridge(id, *to, *at, fire)
            }
        }
    }

    fn owner(&self) -> Result<InternedId> {
        self.room
            .world
            .sim()
            .session()
            .current_house()
            .context("missing human house")
    }

    fn active(&self, id: u64) -> Result<&GameEntity> {
        let owner = self.owner()?;
        self.room
            .world
            .sim()
            .entities()
            .get(id)
            .filter(|e| {
                e.owner() == owner
                    && e.is_active()
                    && e.is_alive()
                    && !e.in_limbo()
                    && !e.is_warped_out()
                    && !e.passenger_role().is_inside_transport()
            })
            .with_context(|| format!("actor {id} is no longer active"))
    }

    fn own(&self, ty: &str) -> Result<Vec<u64>> {
        let sim = self.room.world.sim();
        let owner = self.owner()?;
        Ok(sim
            .entities()
            .iter_sorted()
            .filter_map(|(id, e)| {
                (e.owner() == owner
                    && sim
                        .interner()
                        .resolve(e.type_ref())
                        .eq_ignore_ascii_case(ty)
                    && self.active(id).is_ok())
                .then_some(id)
            })
            .collect())
    }

    fn actor(&self, ty: &str, from: Option<Cell>) -> Result<u64> {
        let matching = self
            .own(ty)?
            .into_iter()
            .filter(|&id| from.is_none_or(|p| self.active(id).is_ok_and(|e| cell(e) == p)))
            .collect::<Vec<_>>();
        ensure!(
            matching.len() == 1,
            "expected exactly one owned {ty} at {from:?}, found {}. Specify its starting cell to disambiguate",
            matching.len()
        );
        Ok(matching[0])
    }

    fn check_cell(&self, c: Cell) -> Result<()> {
        ensure!(
            c.iter().all(|&v| v < 4096)
                && self
                    .room
                    .world
                    .sim()
                    .map_cell_in_bounds((c[0] as i16, c[1] as i16)),
            "cell {c:?} is outside the map"
        );
        Ok(())
    }

    fn wait(&mut self, n: u32) -> Result<()> {
        ensure!(
            self.room.frame < self.limit,
            "trial reached the frame limit"
        );
        let mut remaining = n.min(self.limit - self.room.frame);
        while remaining > 0 {
            let batch = if self.shooter.is_some() { 1 } else { remaining };
            self.room.run(batch, &[])?;
            self.observe_shooter()?;
            ensure!(!self.room.ended, "match ended before the check completed");
            remaining -= batch;
        }
        Ok(())
    }

    fn issue(&mut self, command: Value) -> Result<()> {
        ensure!(
            self.room.frame < self.limit,
            "trial reached the frame limit"
        );
        let frame = self.room.frame + 1;
        let result = self.room.run(1, std::slice::from_ref(&command));
        let receipt = result.as_ref().ok().and_then(|v| v.first()).cloned();
        self.log
            .push(json!({"frame":frame,"order":command,"receipt":receipt}));
        let rows = result?;
        ensure!(accepted_order(&rows), "receiver refused order: {rows:?}");
        self.observe_shooter()?;
        ensure!(!self.room.ended, "match ended during order");
        Ok(())
    }
}

fn accepted_order(rows: &[Value]) -> bool {
    rows.len() == 1 && rows[0]["observed"] == true && rows[0]["applied"] == true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_receiver_result_is_never_an_accepted_order() {
        assert!(!accepted_order(&[]));
        assert!(!accepted_order(&[json!({"observed":false,"applied":null})]));
        assert!(!accepted_order(&[json!({"observed":true,"applied":false})]));
        assert!(!accepted_order(&[json!({"applied":true})]));
        assert!(accepted_order(&[json!({"observed":true,"applied":true})]));
    }
    #[test]
    fn field_trials_require_specific_evidence_and_bounded_inputs() -> Result<()> {
        for bad in [
            json!({"kind":"mine","country":"Yuri"}),
            json!({"kind":"shipyard"}),
            json!({"kind":"shipyard","to":[22,33],"survey":{"unit":"ADOG","facility":"GAPILE","to":[4096,12]}}),
            json!({"kind":"shipyard","to":[22,33],"survey":{"unit":"ADOG","facility":"../other","to":[33,12]}}),
            json!({"kind":"move","to":[45,12],"frames":15001}),
            json!({"kind":"bridge","at":[55,12],"to":[75,12]}),
            json!({"kind":"bridge","at":[55,12],"to":[75,12],"gun":"HTNK","mobilize":["NAWEAP"]}),
            json!({"kind":"move","to":[45,12],"skipFog":true}),
            json!({"kind":"move","to":[5000,12]}),
            json!({"kind":"move","to":[45,12],"unit":"../other"}),
        ] {
            assert!(Case::parse(&bad).is_err(), "{bad}");
        }
        Case::parse(
            &json!({"kind":"shipyard","to":[22,33],"survey":{"unit":"ADOG","facility":"GAPILE","to":[33,12]}}),
        )?;
        assert_eq!(
            Case::parse(&json!({"kind":"mine","country":"Russia"}))?
                .side
                .miner,
            Some("HARV")
        );
        assert_eq!(
            Case::parse(&json!({"kind":"shipyard","country":"Yuri","to":[33,11]}))?
                .side
                .ship,
            "BSUB"
        );
        Ok(())
    }
}
