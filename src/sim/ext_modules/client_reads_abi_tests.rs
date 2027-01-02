//! Exercise the real client imports and their memory layout. The probe
//! routes reads through ClientView, using client_set only to report the
//! guest's result buffers (ClientModule's memory is private to wasm-ext).

use super::*;
use crate::sim::ext_modules::client_reads as reads;
use vera20k_wasm_ext::client::CLIENT_MAP_FRAME_BUDGET;
use vera20k_wasm_ext::{ActionParams, ClientHost, ClientModule, Limits, NodeInit, Order};

struct Probe<'a> {
    view: ClientView<'a>,
    results: Vec<i64>,
}

impl ClientHost for Probe<'_> {
    fn get(&mut self, reference: i64, prop: i32) -> Result<(i64, Status), Invalid> {
        reads::get(&self.view, reference, prop)
    }

    fn find(&mut self, query: &Query, cap: usize) -> Result<(FindPage, Status), Invalid> {
        reads::find(&self.view, query, cap)
    }

    fn var_get(&mut self, scope: i64, var: i32) -> Result<(i64, Status), Invalid> {
        reads::var_get(&self.view, scope, var)
    }

    fn set(&mut self, _: i64, _: i32, value: i64) -> Result<Status, Invalid> {
        self.results.push(value);
        Ok(Status::Ok)
    }

    fn frame(&mut self) -> i32 {
        0
    }

    fn log(&mut self, _: &str) {}

    fn has_kind(&mut self, table: i32, id: i32) -> bool {
        reads::has_kind(&self.view, table, id)
    }

    fn lookup(&mut self, kind: i32, name: &str) -> Result<(i32, Status), Invalid> {
        reads::lookup(&self.view, kind, name)
    }

    fn name_of(&mut self, kind: i32, id: i32) -> Result<(String, Status), Invalid> {
        reads::name_of(&self.view, kind, id)
    }

    fn set_bytes(&mut self, _: i64, _: i32, _: &[u8]) -> Result<Status, Invalid> {
        unreachable!()
    }

    fn node_create(&mut self, _: i32, _: i64, _: &[NodeInit]) -> Result<(i64, Status), Invalid> {
        unreachable!()
    }

    fn node_remove(&mut self, _: i64) -> Result<Status, Invalid> {
        unreachable!()
    }

    fn node_find(&mut self, _: &str) -> Result<(i64, Status), Invalid> {
        unreachable!()
    }

    fn action(
        &mut self,
        _: i32,
        _: i64,
        _: &ActionParams,
        _: &str,
        _: &[u8],
    ) -> Result<Status, Invalid> {
        unreachable!()
    }

    fn send_order(&mut self, _: &Order) -> Result<Status, Invalid> {
        unreachable!()
    }

    fn send_message(&mut self, _: &[u8]) -> Result<Status, Invalid> {
        unreachable!()
    }

    fn storage_read(&mut self, _: &str) -> Result<(Option<Vec<u8>>, Status), Invalid> {
        unreachable!()
    }

    fn storage_write(&mut self, _: &str, _: &[u8]) -> Result<Status, Invalid> {
        unreachable!()
    }

    fn status_template(&mut self, _: &str) -> Result<Status, Invalid> {
        unreachable!()
    }
}

#[test]
fn guest_batch_sees_the_same_restricted_values_as_scalar_reads() {
    let mut scene = scene();
    let hidden = scene.fogged_tank;
    aim(&mut scene, TargetKind::Entity(hidden));
    declare_vars(&mut scene);
    scene
        .sim_mut()
        .ext_modules_mut()
        .vars
        .set(1006, Holder::Object(hidden), 77);
    let wat = format!(
        r#"(module
            (import "vera:client@1.0" "client_get_many"
                (func $many (param i32 i32 i32 i32 i32 i32) (result i32)))
            (import "vera:client@1.0" "client_get" (func $get (param i64 i32 i32) (result i32)))
            (import "vera:client@1.0" "client_var_get" (func $var (param i64 i32 i32) (result i32)))
            (import "vera:client@1.0" "client_find"
                (func $find (param i32 i32 i32 i32 i32) (result i32)))
            (import "vera:client@1.0" "client_set" (func $set (param i64 i32 i64) (result i32)))
            (memory (export "memory") 1)
            (func $report (param i64)
                (drop (call $set (i64.const 0) (i32.const {hp}) (local.get 0))))
            (func $code (param i32)
                (call $report (i64.extend_i32_s (local.get 0))))
            (func (export "client_on_start")
                ;; Three references by two properties, row major.
                (i64.store (i32.const 0) (i64.const {hidden}))
                (i64.store (i32.const 8) (i64.const {actor}))
                (i64.store (i32.const 16) (i64.const {spy}))
                (i32.store (i32.const 24) (i32.const {target}))
                (i32.store (i32.const 28) (i32.const {hp}))
                (call $code (call $many (i32.const 0) (i32.const 3) (i32.const 24)
                                        (i32.const 2) (i32.const 32) (i32.const 80)))
                (call $code (i32.load (i32.const 80)))
                (call $report (i64.load (i32.const 32)))
                (call $report (i64.load (i32.const 40)))
                (call $report (i64.load (i32.const 48)))
                (call $report (i64.load (i32.const 56)))
                (call $report (i64.load (i32.const 64)))
                (call $report (i64.load (i32.const 72)))
                (call $code (call $get (i64.const {actor}) (i32.const {target}) (i32.const 88)))
                (call $report (i64.load (i32.const 88)))
                (call $code (call $var (i64.const {hidden}) (i32.const 1006) (i32.const 96)))
                (call $report (i64.load (i32.const 96)))
                ;; Objects, whole map, after = first hidden allocation.
                (i64.store (i32.const 176) (i64.const {hidden}))
                (call $code (call $find (i32.const 128) (i32.const 64) (i32.const 192)
                                        (i32.const 8) (i32.const 256)))
                (call $code (i32.load (i32.const 256)))
                (call $report (i64.load (i32.const 264)))
                (call $report (i64.load (i32.const 192)))
            ))"#,
        actor = scene.own_tank,
        spy = scene.spy,
        target = prop("Target"),
        hp = prop("Health"),
    );
    let bytes = wat::parse_str(&wat).expect("valid WAT");
    let mut guest = ClientModule::load(&bytes, Limits::MAP, CLIENT_MAP_FRAME_BUDGET).unwrap();
    let mut probe = Probe {
        view: scene.player().for_source(Source::Map),
        results: Vec::new(),
    };
    guest.init(&mut probe).unwrap();
    guest.start(&mut probe).unwrap();
    assert_eq!(
        probe.results,
        vec![
            Status::Gone as i64,
            6,
            0,
            0, // hidden object
            0,
            300, // own object with hidden target
            0,
            125, // enemy disguised as a GI
            Status::Ok as i64,
            0,
            Status::Gone as i64,
            0,
            Status::Ok as i64,
            1,
            0,
            scene.spy as i64,
        ]
    );
}
