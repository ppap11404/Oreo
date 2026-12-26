//! Gameplay-owned columns, keyed by the *complete* simulation reference. Never
//! cache a pointer into EntityStore. Health, movement, ownership, etc. stay
//! authoritative in the simulation and are read through SimHost.
//!
//! The store belongs to a single Lua VM. Its operations are replayed from the
//! same inputs, not recorded as extra external replies. Keep the wire protocol
//! private to the SDK and ordered independently of allocations and Hash seeds.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;

const MAX_ROWS: usize = 65_536;
const MAX_WORDS: usize = 262_144;
const MAX_PLUGIN_ROWS: usize = 32_768;
const MAX_PLUGIN_WORDS: usize = 131_072;
const MAX_FIELDS: usize = 16;
const MAX_AGENTS: usize = 4096;
const MAX_KIND: i64 = 1024;
const MAX_PAGE: i64 = 256;
const LIMIT: i32 = 3;
const BAD_REQUEST: i32 = 4;

#[derive(Default)]
struct Namespace {
    entities: BTreeMap<i64, BTreeMap<i64, Box<[i64]>>>,
    // Native scheduler entries are unique even after rapid retarget/restart.
    // No tombstones, polling of idle agents, or dependence on wall clock.
    due: BTreeSet<(i64, i64)>,
    actors: BTreeMap<i64, i64>,
    rows: usize,
    words: usize,
}

#[derive(Default)]
pub(super) struct Components {
    plugins: BTreeMap<i64, Namespace>,
    rows: usize,
    words: usize,
}

fn reference(id: i64) -> bool {
    (1..1 << 46).contains(&id)
}

fn kind(id: i64) -> bool {
    (1..=MAX_KIND).contains(&id)
}

impl Components {
    // 1 replace row, 2 read, 3 remove, 4 membership, 5 intersection,
    // 6 clear entity, 7 counts, 8 project one field in a batch, 9 clear slot.
    // 10 schedule or replace, 11 cancel, 12 pop due, 13 peek earliest.
    // 14 write one field on existing rows, validating the entire batch first.
    // The caller precharges bounded work including empty query pages.
    fn request(
        &mut self,
        [op, slot, id, ty, arg]: [i64; 5],
        input: &[i64],
    ) -> Result<Vec<i64>, i32> {
        if !(1..=33).contains(&slot) {
            return Err(BAD_REQUEST);
        }
        if matches!(op, 1..=4 | 6) && !reference(id) || matches!(op, 1..=4 | 8) && !kind(ty) {
            return Err(BAD_REQUEST);
        }
        let ns = self.plugins.entry(slot).or_default();
        let get = |entity| ns.entities.get(&entity).and_then(|row| row.get(&ty));
        match op {
            1 if (1..=MAX_FIELDS).contains(&input.len()) => {
                let old = get(id).map_or(0, |v| v.len());
                if old != 0 && old != input.len() {
                    return Err(BAD_REQUEST);
                }
                if old == 0 {
                    if ns.rows >= MAX_PLUGIN_ROWS
                        || self.rows >= MAX_ROWS
                        || ns.words + input.len() > MAX_PLUGIN_WORDS
                        || self.words + input.len() > MAX_WORDS
                    {
                        return Err(LIMIT);
                    }
                    ns.rows += 1;
                    self.rows += 1;
                    ns.words += input.len();
                    self.words += input.len();
                }
                ns.entities.entry(id).or_default().insert(ty, input.into());
                Ok(vec![i64::from(old == 0)])
            }
            2 => Ok(get(id).map_or_else(Vec::new, |v| v.to_vec())),
            3 => {
                let Some(row) = ns.entities.get_mut(&id) else {
                    return Ok(vec![0]);
                };
                let Some(old) = row.remove(&ty) else {
                    return Ok(vec![0]);
                };
                if row.is_empty() {
                    ns.entities.remove(&id);
                }
                ns.rows -= 1;
                self.rows -= 1;
                ns.words -= old.len();
                self.words -= old.len();
                Ok(vec![1])
            }
            4 => Ok(vec![i64::from(get(id).is_some())]),
            5 if (id == 0 || reference(id))
                && (1..=MAX_PAGE).contains(&arg)
                && input.len() <= MAX_FIELDS
                && input.iter().copied().all(kind) =>
            {
                // Cursor always advances over *examined* objects. A selective
                // query may legitimately return zero matches and a next page.
                let mut page = vec![0];
                let mut iter = ns.entities.range((Excluded(id), Unbounded)).peekable();
                for _ in 0..MAX_PAGE {
                    let Some((&entity, row)) = iter.next() else {
                        break;
                    };
                    if input.iter().all(|col| row.contains_key(col)) {
                        page.push(entity);
                    }
                    if page.len() > arg as usize {
                        if iter.peek().is_some() {
                            page[0] = entity;
                        }
                        return Ok(page);
                    }
                    page[0] = entity;
                }
                if iter.peek().is_none() {
                    page[0] = 0;
                }
                Ok(page)
            }
            6 => {
                let Some(row) = ns.entities.remove(&id) else {
                    return Ok(vec![0]);
                };
                let n = row.values().map(|v| v.len()).sum::<usize>();
                ns.rows -= row.len();
                ns.words -= n;
                self.rows -= row.len();
                self.words -= n;
                Ok(vec![row.len() as i64])
            }
            7 => Ok(vec![
                ns.entities.len() as i64,
                ns.rows as i64,
                ns.words as i64,
            ]),
            8 if (1..=MAX_FIELDS as i64).contains(&arg)
                && input.len() <= MAX_PAGE as usize
                && input.iter().copied().all(reference) =>
            {
                // Alternating presence and value avoids an ambiguous sentinel.
                let mut out = Vec::with_capacity(input.len() * 2);
                for &entity in input {
                    if let Some(&value) = get(entity).and_then(|row| row.get(arg as usize - 1)) {
                        out.extend([1, value]);
                    } else {
                        out.extend([0, 0]);
                    }
                }
                Ok(out)
            }
            9 => {
                self.rows -= ns.rows;
                self.words -= ns.words;
                self.plugins.remove(&slot);
                Ok(Vec::new())
            }
            10 if reference(id) && (0..=u32::MAX as i64).contains(&arg) => {
                if ns.actors.len() >= MAX_AGENTS && !ns.actors.contains_key(&id) {
                    return Err(LIMIT);
                }
                if let Some(old) = ns.actors.insert(id, arg) {
                    ns.due.remove(&(old, id));
                }
                ns.due.insert((arg, id));
                Ok(Vec::new())
            }
            11 if reference(id) => {
                if let Some(old) = ns.actors.remove(&id) {
                    ns.due.remove(&(old, id));
                }
                Ok(Vec::new())
            }
            12 if (0..=u32::MAX as i64).contains(&id) && (1..=MAX_PAGE).contains(&arg) => {
                let mut out = Vec::new();
                for _ in 0..arg {
                    let Some(&(due, actor)) = ns.due.first() else {
                        break;
                    };
                    if due > id {
                        break;
                    }
                    ns.due.pop_first();
                    ns.actors.remove(&actor);
                    out.extend([actor, due]);
                }
                Ok(out)
            }
            13 => Ok(vec![
                ns.actors.len() as i64,
                ns.due.first().map_or(-1, |x| x.0),
            ]),
            14 if kind(ty)
                && (1..=MAX_FIELDS as i64).contains(&arg)
                && !input.is_empty()
                && input.len() <= MAX_PAGE as usize
                && input.len() % 2 == 0 =>
            {
                let field = arg as usize - 1;
                let mut unique = BTreeSet::new();
                for pair in input.chunks_exact(2) {
                    if !reference(pair[0]) || !unique.insert(pair[0]) {
                        return Err(BAD_REQUEST);
                    }
                    if get(pair[0]).is_none_or(|row| field >= row.len()) {
                        return Ok(vec![0]);
                    }
                }
                for pair in input.chunks_exact(2) {
                    let row = ns.entities.get_mut(&pair[0]).unwrap().get_mut(&ty).unwrap();
                    row[field] = pair[1];
                }
                Ok(vec![1])
            }
            _ => Err(BAD_REQUEST),
        }
    }

    pub(super) fn dispatch(
        &mut self,
        args: &[i64; 8],
        memory: &mut [u8],
        left: &mut u64,
    ) -> Option<i32> {
        let [op, slot, id, ty, arg, len, _, _] = *args;
        let len = usize::try_from(len)
            .ok()
            .filter(|&n| n <= MAX_PAGE as usize)?;
        let work = match op {
            5 => {
                (if len == 0 {
                    arg.clamp(1, MAX_PAGE)
                } else {
                    MAX_PAGE
                }) as u64
                    * (2 + len as u64)
            }
            6 => 128,
            12 => 24 * arg.clamp(1, MAX_PAGE) as u64,
            10 | 11 => 24,
            _ => len as u64 * 4,
        };
        *left = left.checked_sub(crate::HOST_CALL_COST + work)?;
        let input = memory
            .get(256..256 + len * 8)?
            .chunks_exact(8)
            .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        match self.request([op, slot, id, ty, arg], &input) {
            Ok(words) => {
                memory
                    .get_mut(..4)?
                    .copy_from_slice(&(words.len() as u32).to_le_bytes());
                for (chunk, n) in memory
                    .get_mut(4096..4096 + 8 * words.len())?
                    .chunks_exact_mut(8)
                    .zip(words)
                {
                    chunk.copy_from_slice(&n.to_le_bytes());
                }
                Some(0)
            }
            Err(status) => Some(status),
        }
    }
}
