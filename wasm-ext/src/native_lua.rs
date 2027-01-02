//! A statically linked Lua state per mod. Only host arguments cross the C
//! boundary. Save files carry deterministic inputs, never native pointers.
//! Restore plays the Lua callbacks against recorded replies, with NO SimHost.
//! No order, mutation, notification or random draw can run twice.
mod components;
mod ui;
use crate::{
    Export, Fault, ModuleState, SimHost,
    host::{self, Ctx, Guest, Stop},
    sections::Sections,
};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_int, c_void};
use std::ptr::NonNull;
use std::sync::Arc;
pub use ui::PresentationLua;

type Dispatch = unsafe extern "C" fn(*mut c_void, c_int, *const i64, *mut u8, *mut u64) -> i64;
unsafe extern "C" {
    fn oreo_lua_check(src: *const u8, len: usize, error: *mut u8) -> c_int;
    fn oreo_lua_create(callback: Dispatch) -> *mut c_void;
    fn oreo_lua_destroy(vm: *mut c_void);
    fn oreo_lua_run(
        vm: *mut c_void,
        host: *mut c_void,
        entry: c_int,
        left: *mut u64,
        source: *const u8,
        len: usize,
        events: *const u8,
        count: c_int,
        error: *mut u8,
        answer: *mut i64,
    ) -> c_int;
}

/// Parse text without running it or installing game imports. Diagnostics
/// include the line in the original plugin, before the match is committed.
pub fn check_lua(source: &str) -> Result<(), String> {
    let mut error = [0u8; 240];
    // SAFETY: the input lives through this synchronous call. The C side
    // writes at most 239 bytes and closes the temporary state on all paths.
    let rc = unsafe { oreo_lua_check(source.as_ptr(), source.len(), error.as_mut_ptr()) };
    if rc == 0 {
        return Ok(());
    }
    let msg = String::from_utf8_lossy(&error);
    Err(if error[0] == 0 {
        "Lua syntax check failed".into()
    } else {
        msg.trim_end_matches('\0').to_owned()
    })
}

const CHUNK: usize = 128 * 1024;
const LIMIT: usize = 64 * 1024 * 1024;
const RAW_LIMIT: usize = 1024 * 1024 * 1024;
const MAX_CALL: usize = 16 * 1024 * 1024;
const SEED: u64 = 0xcbf29ce484222325;
const ERROR: i64 = i64::MIN;

/// Bounded, write-only from the gameplay VM. Reconstructed during history
/// replay. The presentation thread only sees borrowed or copied Rust data.
#[derive(Default, Debug)]
pub struct GameplayView {
    values: BTreeMap<i64, BTreeMap<String, i64>>,
    count: usize,
    trace: VecDeque<String>,
    trace_writes: u64,
    // Append-only in order of failure. There is at most one entry per
    // retired plugin. Neither count nor text is available to Lua.
    faults: Vec<(i64, String)>,
}
impl GameplayView {
    pub fn get(&self, scope: i64, key: &str) -> Option<i64> {
        self.values.get(&scope)?.get(key).copied()
    }
    pub fn fields(&self, scope: i64) -> impl Iterator<Item = (&str, i64)> {
        self.values
            .get(&scope)
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.as_str(), *v))
    }
    /// Local-only explanations, never consumed by the simulation or its hash.
    pub fn faults(&self) -> impl Iterator<Item = (i64, &str)> {
        self.faults.iter().map(|(slot, s)| (*slot, s.as_str()))
    }
    pub fn fault_count(&self) -> usize {
        self.faults.len()
    }
    /// Monotonic sequence for local diagnostic readers. It detects identical
    /// messages and eviction before a frame observer could see a full burst.
    /// Like the text ring, it is never visible to simulation code or hashing.
    pub fn trace_writes(&self) -> u64 {
        self.trace_writes
    }
    pub fn trace(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.trace.iter().map(String::as_str)
    }
    fn put(&mut self, scope: i64, k: &str, value: Option<i64>) -> i32 {
        if let Some(n) = value {
            // Retiring a namespace drops its published state, including
            // command routes, without walking every world object in Lua.
            // Keep the budget and diagnostic counters for the developer HUD.
            if scope == -1
                && let Some(id) = k.strip_suffix(":disabled")
            {
                let prefix = format!("{id}:");
                self.values.retain(|&scope, fields| {
                    let before = fields.len();
                    fields.retain(|name, _| {
                        let Some(suffix) = name.strip_prefix(&prefix) else {
                            return true;
                        };
                        scope == -1
                            && !suffix.starts_with("cmd.")
                            && !suffix.starts_with("duration.")
                    });
                    self.count -= before - fields.len();
                    !fields.is_empty()
                });
            }
            if let Some(old) = self.values.get_mut(&scope).and_then(|map| map.get_mut(k)) {
                *old = n;
            } else {
                // Keep diagnostic slots even if a gameplay script floods
                // its own published values just before suspension.
                if self.count >= if scope < 0 { 32768 } else { 31744 } {
                    return 3;
                }
                self.values
                    .entry(scope)
                    .or_default()
                    .insert(k.to_owned(), n);
                self.count += 1;
            }
        } else if let Some(map) = self.values.get_mut(&scope) {
            if map.remove(k).is_some() {
                self.count -= 1;
            }
            if map.is_empty() {
                self.values.remove(&scope);
            }
        }
        0
    }
}

pub(crate) struct Lua {
    pub view: GameplayView,
    components: components::Components,
    pub answer: Option<i64>,
    pub flight: Option<(crate::decide::ProjectileStep, Option<i64>)>,
    vm: NonNull<c_void>,
    sections: Arc<Sections>,
    blocks: Vec<u8>,
    raw_bytes: usize,
    tail: Vec<u8>,
    pub digest: u64,
}
// SAFETY: The C VM is independently allocated and never stored in TLS. It
// can move between threads. Only an exclusive Rust borrow enters the VM.
unsafe impl Send for Lua {}
// SAFETY: Shared methods inspect Rust-owned data only, never the VM.
unsafe impl Sync for Lua {}
impl Drop for Lua {
    fn drop(&mut self) {
        // SAFETY: unique allocation from oreo_lua_create, closed exactly once.
        unsafe { oreo_lua_destroy(self.vm.as_ptr()) };
    }
}

struct Bridge<'a> {
    ctx: Ctx,
    replies: &'a mut Vec<u8>,
    replay: Option<&'a [u8]>,
    trace: u64,
    view: &'a mut GameplayView,
    components: &'a mut components::Components,
}
struct Scratch<'a> {
    ctx: &'a mut Ctx,
    bytes: &'a mut [u8],
    writes: &'a mut Vec<u8>,
    left: u64,
}
impl Guest for Scratch<'_> {
    fn ctx(&self) -> &Ctx {
        self.ctx
    }
    fn ctx_mut(&mut self) -> &mut Ctx {
        self.ctx
    }
    fn meter(&mut self) -> u64 {
        self.left
    }
    fn set_meter(&mut self, ops: u64) {
        self.left = ops
    }
    fn memory_len(&mut self) -> Option<usize> {
        Some(self.bytes.len())
    }
    fn read_memory(&mut self, off: usize, buf: &mut [u8]) -> bool {
        let Some(data) = self.bytes.get(off..off.saturating_add(buf.len())) else {
            return false;
        };
        buf.copy_from_slice(data);
        true
    }
    fn write_memory(&mut self, off: usize, src: &[u8]) -> bool {
        let Some(dest) = self.bytes.get_mut(off..off.saturating_add(src.len())) else {
            return false;
        };
        if off >= u16::MAX as usize || src.len() > u16::MAX as usize {
            return false;
        }
        dest.copy_from_slice(src);
        self.writes.extend_from_slice(&(off as u16).to_le_bytes());
        self.writes
            .extend_from_slice(&(src.len() as u16).to_le_bytes());
        self.writes.extend_from_slice(src);
        true
    }
}

fn import(g: &mut dyn Guest, op: i32, a: &[i64; 8]) -> Result<i32, Stop> {
    let [x, y, z, t, u, v, w, q] = a.map(|i| i as i32);
    match op {
        0 => host::frame(g),
        1 => host::random(g, x, y, z),
        2 => host::log(g, x, y).map(|()| 0),
        3 => host::has_kind(g, x, y),
        4 => host::lookup(g, x, y, z, t),
        5 => host::name_of(g, x, y, z, t, u),
        6 => host::get(g, a[0], y, z),
        7 => host::set(g, a[0], y, a[2]),
        8 => host::modify(g, a[0], y, z, a[3], u, a[5], w, q),
        9 => host::unmodify(g, a[0]),
        10 => host::find(g, x, y, z, t, u),
        11 => host::var_get(g, a[0], y, z),
        12 => host::var_set(g, a[0], y, a[2]),
        13 => host::action(g, x, a[1], z, t, u),
        14 => host::trigger_create(g, x, y, z),
        15 => host::trigger_remove(g, a[0]),
        16 => host::trigger_bind(g, a[0], a[1]),
        17 => host::send_notify(g, a[0], y, z, t),
        18 => host::get_many(g, x, y, z, t, u, v),
        _ => Err(Stop),
    }
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (part, rest) = data.split_at_checked(n)?;
    *data = rest;
    Some(part)
}
fn pop32(data: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take(data, 4)?.try_into().ok()?))
}
fn hash(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |v, b| (v ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}
/// Private SDK operation. Only packed cells and numbers enter the
/// predicate. Neither a host read nor a non-deterministic reply is needed.
/// The return value is the exact cell distance squared, or -1 on a miss.
fn target_distance(args: &[i64; 8]) -> Option<i32> {
    use crate::geometry::Shape;
    let cell = |value: i64| {
        (value >> 32 == 2 << 16).then_some([((value >> 16) & 65535) as i32, (value & 65535) as i32])
    };
    let from = cell(args[1])?;
    let aim = cell(args[2])?;
    let point = cell(args[3])?;
    let extent = i32::try_from(args[4]).ok()?;
    let shape = match args[0] {
        1 => Shape::Circle {
            center: aim,
            radius: extent,
        },
        2 => Shape::Segment {
            from,
            to: aim,
            half_width: extent,
        },
        3 => Shape::Cone {
            from,
            through: aim,
            radius: extent,
            angle: i32::try_from(args[5]).ok()?,
        },
        _ => return None,
    };
    // Ability ranges are bounded by the SDK validator. Out-of-contract
    // coordinates cannot wrap or turn a very distant point into a hit.
    i32::try_from(shape.hit(point)?).ok()
}

impl Bridge<'_> {
    fn dispatch(
        &mut self,
        op: i32,
        a: &[i64; 8],
        memory: &mut [u8],
        left: &mut u64,
    ) -> Option<i32> {
        if op == 22 {
            // The native callback guard is the only writer. Do not let
            // platform-dependent error messages change any observable reply.
            if (1..=33).contains(&a[0])
                && (0..=384).contains(&a[1])
                && !self.view.faults.iter().any(|(slot, _)| *slot == a[0])
            {
                let text = String::from_utf8_lossy(&memory[256..256 + a[1] as usize]);
                self.view.faults.push((
                    a[0],
                    text.chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect(),
                ));
            }
            return Some(0);
        }
        self.trace = hash(self.trace, &[op as u8]);
        for value in a {
            self.trace = hash(self.trace, &value.to_le_bytes());
        }
        // Hash the referenced input as well as the scalar parameters. Never
        // hash native addresses, the allocator, or unused scratch bytes.
        let n = match op {
            2 | 19 | 20 => a[1],
            4 => a[2],
            10 | 14 => a[1],
            17 => a[3],
            18 => 8 * a[1],
            21 => 8 * a[5],
            _ => 0,
        };
        if op == 13 {
            self.trace = hash(self.trace, &memory[32..104]);
        }
        if op == 18 {
            self.trace = hash(self.trace, &memory[3072..3072 + 4 * a[3] as usize]);
        }
        let n = if op == 13 {
            u32::from_le_bytes(memory[92..96].try_into().ok()?) as usize
        } else {
            n as usize
        };
        self.trace = hash(self.trace, memory.get(256..256usize.checked_add(n)?)?);
        // Derived outputs have no host replies. Run the same bounded
        // operation when restoring, even with no game context attached.
        if op == 23 {
            *left = left.checked_sub(crate::HOST_CALL_COST)?;
            let result = target_distance(a).unwrap_or(-1);
            self.trace = hash(self.trace, &result.to_le_bytes());
            return Some(result);
        }
        if op == 21 {
            let status = self.components.dispatch(a, memory, left)?;
            self.trace = hash(self.trace, &status.to_le_bytes());
            if status == 0 {
                let words = u32::from_le_bytes(memory[..4].try_into().ok()?) as usize;
                self.trace = hash(self.trace, &memory[..4]);
                self.trace = hash(self.trace, memory.get(4096..4096 + 8 * words)?);
            }
            return Some(status);
        }
        if matches!(op, 19 | 20) {
            *left = left.checked_sub(crate::HOST_CALL_COST + n as u64)?;
            let data = memory.get(256..256 + n)?;
            if op == 19 {
                let key = std::str::from_utf8(data).ok()?;
                return Some(self.view.put(a[0], key, (a[3] == 0).then_some(a[2])));
            }
            self.view.trace_writes = self.view.trace_writes.saturating_add(1);
            if self.view.trace.len() >= 64 {
                self.view.trace.pop_front();
            }
            self.view
                .trace
                .push_back(String::from_utf8_lossy(data).into_owned());
            return Some(0);
        }
        if let Some(data) = &mut self.replay {
            if take(data, 1)?[0] != op as u8 {
                return None;
            }
            let result = pop32(data)? as i32;
            let cost = if op == 0 {
                crate::HOST_CALL_COST
            } else {
                u64::from(pop32(data)?)
            };
            *left = left.checked_sub(cost)?;
            if op != 0 {
                loop {
                    let off = u16::from_le_bytes(take(data, 2)?.try_into().ok()?) as usize;
                    if off == u16::MAX as usize {
                        break;
                    }
                    let len = u16::from_le_bytes(take(data, 2)?.try_into().ok()?) as usize;
                    memory
                        .get_mut(off..off + len)?
                        .copy_from_slice(take(data, len)?);
                }
            }
            return Some(result);
        }
        if self.replies.len() > MAX_CALL {
            self.ctx.fault = Some(Fault::Budget);
            return None;
        }
        let start = self.replies.len();
        self.replies.push(op as u8);
        self.replies.resize(start + if op == 0 { 5 } else { 9 }, 0);
        let mut g = Scratch {
            ctx: &mut self.ctx,
            bytes: memory,
            writes: self.replies,
            left: *left,
        };
        let result = import(&mut g, op, a).ok()?;
        let cost = left.saturating_sub(g.left);
        *left = g.left;
        self.replies[start + 1..start + 5].copy_from_slice(&result.to_le_bytes());
        if op != 0 {
            self.replies[start + 5..start + 9].copy_from_slice(&(cost as u32).to_le_bytes());
            self.replies.extend_from_slice(&u16::MAX.to_le_bytes());
        }
        Some(result)
    }
}

unsafe extern "C" fn dispatch(
    host: *mut c_void,
    op: c_int,
    params: *const i64,
    buf: *mut u8,
    remaining: *mut u64,
) -> i64 {
    // SAFETY: native.c passes the live bridge from run(), a fully initialized
    // eight-word array, a separate 64 KiB scratch area and its counter. These
    // borrows end before C resumes. Lua cannot access any of these pointers.
    let (bridge, args, bytes, left) = unsafe {
        (
            &mut *host.cast::<Bridge<'_>>(),
            &*params.cast::<[i64; 8]>(),
            std::slice::from_raw_parts_mut(buf, 65536),
            &mut *remaining,
        )
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bridge.dispatch(op, args, bytes, left)
    }))
    .ok()
    .flatten()
    .map_or(ERROR, i64::from)
}

/// Load only the generated SDK declarations, with an empty reply stream.
/// A host lookup, mutation or RNG draw has no backing game and cannot be
/// satisfied. No scenario start, player input, timer or frame is dispatched.
pub fn check_gameplay_init(bytes: &[u8], budget: u64) -> Result<u64, String> {
    let src = bytes
        .strip_prefix(crate::NATIVE_LUA_TAG)
        .filter(|s| s.starts_with(crate::GAMEPLAY_HEADER) && s.len() <= 1024 * 1024)
        .ok_or("expected a bundled Gameplay SDK script")?;
    let mut vm = Lua::new(Arc::new(Sections::default()))?;
    vm.run(
        src,
        Export::Init,
        budget.min(5_000_000),
        &[],
        None,
        Some(&[]),
    )
    .map_err(|e| format!("SDK registration: {e:?}"))
}

impl Lua {
    pub fn new(sections: Arc<Sections>) -> Result<Self, String> {
        // SAFETY: dispatch obeys the synchronous callback contract above.
        let vm =
            NonNull::new(unsafe { oreo_lua_create(dispatch) }).ok_or("Lua allocation failed")?;
        Ok(Self {
            vm,
            view: GameplayView::default(),
            components: components::Components::default(),
            answer: None,
            flight: None,
            sections,
            blocks: Vec::new(),
            raw_bytes: 0,
            tail: Vec::new(),
            digest: SEED,
        })
    }
    fn run(
        &mut self,
        source: &[u8],
        export: Export,
        budget: u64,
        events: &[u8],
        host: Option<&mut dyn SimHost>,
        replay: Option<&[u8]>,
    ) -> Result<u64, Fault> {
        let mut ctx = Ctx::new(Arc::clone(&self.sections));
        if let Some(h) = host {
            let ptr: NonNull<dyn SimHost + '_> = NonNull::from(h);
            // SAFETY: the stack-local context and callback cannot outlive h.
            ctx.host = Some(unsafe {
                std::mem::transmute::<NonNull<dyn SimHost + '_>, NonNull<dyn SimHost>>(ptr)
            });
        }
        ctx.export = Some(export);
        ctx.budget = budget;
        let start = self.tail.len();
        let mut left = budget;
        let mut error = [0u8; 240];
        if replay.is_none() {
            self.tail.push(export as u8);
            self.tail.push((events.len() / 120) as u8);
            self.tail.extend_from_slice(&(budget as u32).to_le_bytes());
            self.tail.extend_from_slice(&[0; 4]);
            self.tail.extend_from_slice(events);
        }
        let mut b = Bridge {
            ctx,
            replies: &mut self.tail,
            replay,
            trace: self.digest,
            view: &mut self.view,
            components: &mut self.components,
        };
        // Scalar reply, then native flight fields (lua/native.c flight_reply).
        let mut answer = [0i64; 12];
        // SAFETY: all slices remain live for this protected synchronous call.
        // The VM owns its allocator. All error unwinding occurs within C.
        let rc = unsafe {
            oreo_lua_run(
                self.vm.as_ptr(),
                (&mut b as *mut Bridge<'_>).cast(),
                export as i32,
                &mut left,
                source.as_ptr(),
                source.len(),
                events.as_ptr(),
                (events.len() / 120) as i32,
                error.as_mut_ptr(),
                answer.as_mut_ptr(),
            )
        };
        if rc != 0 || b.replay.is_some_and(|bytes| !bytes.is_empty()) {
            b.replies.truncate(start);
            let message = String::from_utf8_lossy(&error);
            let message = message.trim_end_matches('\0');
            return Err(b.ctx.fault.unwrap_or_else(|| {
                if left == 0 {
                    Fault::Budget
                } else {
                    Fault::Trap(format!("rules.lua: {message}"))
                }
            }));
        }
        let used = budget.saturating_sub(left);
        self.digest = hash(b.trace, &used.to_le_bytes());
        self.answer = (answer[0] != 0).then_some(answer[1]);
        self.flight = (answer[0] == 2).then(|| {
            let mut data = [0; 16];
            data[..8].copy_from_slice(&answer[9].to_le_bytes());
            data[8..].copy_from_slice(&answer[10].to_le_bytes());
            let step = crate::decide::ProjectileStep {
                flags: answer[2] as i32,
                velocity: [3, 4, 5].map(|i| answer[i] as i32),
                position: [6, 7, 8].map(|i| answer[i] as i32),
                data,
            };
            self.digest = hash(
                hash(self.digest, &step.to_bytes()),
                &answer[11].to_le_bytes(),
            );
            (step, (answer[11] != 0).then_some(answer[11]))
        });
        if export == Export::Decide {
            self.digest = hash(
                hash(self.digest, &answer[0].to_le_bytes()),
                &answer[1].to_le_bytes(),
            );
        }
        if let Some(bytes) = replay {
            self.digest = hash(hash(self.digest, events), bytes);
        } else {
            let at = start + 10 + events.len();
            self.raw_bytes += self.tail.len() - start;
            let count = self.tail.len() - at;
            self.tail[start + 6..start + 10].copy_from_slice(&(count as u32).to_le_bytes());
            self.digest = hash(hash(self.digest, events), &self.tail[at..]);
            if self.tail.len() >= CHUNK {
                let chunk = miniz_oxide::deflate::compress_to_vec(&self.tail, 1);
                self.blocks
                    .extend_from_slice(&(chunk.len() as u32).to_le_bytes());
                self.blocks.extend_from_slice(&chunk);
                self.tail.clear();
            }
        }
        Ok(used)
    }
    pub fn call(
        &mut self,
        source: &[u8],
        export: Export,
        budget: u64,
        events: &[u8],
        host: &mut dyn SimHost,
    ) -> Result<u64, Fault> {
        if self.blocks.len() >= LIMIT || self.raw_bytes >= RAW_LIMIT {
            return Err(Fault::Trap("Lua history limit reached".into()));
        }
        self.run(source, export, budget, events, Some(host), None)
    }
    pub fn state(&self) -> ModuleState {
        let mut data = self.blocks.clone();
        if !self.tail.is_empty() {
            let chunk = miniz_oxide::deflate::compress_to_vec(&self.tail, 1);
            data.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
            data.extend_from_slice(&chunk);
        }
        let len = data.len();
        let pages = len.div_ceil(crate::PAGE_BYTES);
        data.resize(pages * crate::PAGE_BYTES, 0);
        ModuleState {
            pages: pages as u32,
            nonzero_pages: data
                .chunks(crate::PAGE_BYTES)
                .enumerate()
                .map(|(i, b)| (i as u32, b.to_vec()))
                .collect(),
            globals: vec![self.digest, len as u64, self.blocks.len() as u64],
        }
    }
    fn replay_chunk(&mut self, src: &[u8], mut data: &[u8]) -> Option<()> {
        while !data.is_empty() {
            let entry = match take(&mut data, 1)?[0] {
                0 if self.digest == SEED => Export::Init,
                1 => Export::ScenarioStart,
                2 => Export::Frame,
                4 => Export::Events,
                5 => Export::Decide,
                6 => Export::Message,
                _ => return None,
            };
            let count = take(&mut data, 1)?[0] as usize;
            let budget = pop32(&mut data)? as u64;
            let n = pop32(&mut data)? as usize;
            if budget > 5_000_000
                || count > crate::MAX_BATCH
                || !match entry {
                    Export::Events => count > 0,
                    Export::Message => count == 1,
                    Export::Decide => count == 2,
                    _ => count == 0,
                }
            {
                return None;
            }
            let events = take(&mut data, count * 120)?;
            let replies = take(&mut data, n)?;
            self.run(src, entry, budget, events, None, Some(replies))
                .ok()?;
        }
        Some(())
    }
    pub fn restore(&mut self, src: &[u8], state: &ModuleState) -> Option<()> {
        let &[digest, len, split] = state.globals.as_slice() else {
            return None;
        };
        let len = usize::try_from(len).ok()?;
        let split = usize::try_from(split).ok()?;
        if len > LIMIT + MAX_CALL + 2 * CHUNK
            || split > len
            || state.pages as usize != len.div_ceil(crate::PAGE_BYTES)
            || state.nonzero_pages.len() != state.pages as usize
        {
            return None;
        }
        let mut blob = Vec::with_capacity(len);
        for (i, (idx, page)) in state.nonzero_pages.iter().enumerate() {
            if *idx as usize != i || page.len() != crate::PAGE_BYTES {
                return None;
            }
            blob.extend_from_slice(page);
        }
        let mut data = &blob[..len];
        let mut total = 0usize;
        while !data.is_empty() {
            let start = len - data.len();
            let n = pop32(&mut data)? as usize;
            let chunk = miniz_oxide::inflate::decompress_to_vec_with_limit(
                take(&mut data, n)?,
                MAX_CALL + 2 * CHUNK,
            )
            .ok()?;
            total = total.checked_add(chunk.len())?;
            if total > RAW_LIMIT + MAX_CALL + 2 * CHUNK || chunk.is_empty() {
                return None;
            }
            self.replay_chunk(src, &chunk)?;
            if start == split {
                if !data.is_empty() || chunk.len() >= CHUNK {
                    return None;
                }
                self.tail = chunk;
            } else if len - data.len() > split || chunk.len() < CHUNK {
                return None;
            }
        }
        self.raw_bytes = total;
        self.blocks.extend_from_slice(&blob[..split]);
        (self.digest == digest).then_some(())
    }
}
