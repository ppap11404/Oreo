//! A separate presentation-only Lua interpreter. No simulation pointers,
//! shared VM state, host imports or return channel except a bounded string.
use std::{
    ffi::{c_int, c_void},
    ptr::NonNull,
};

unsafe extern "C" {
    fn oreo_ui_run(
        vm: *mut c_void,
        entry: c_int,
        text: *const u8,
        len: usize,
        event: *const i64,
        out: *mut u8,
        size: usize,
    ) -> c_int;
}

pub struct PresentationLua {
    vm: NonNull<c_void>,
    buffer: Vec<u8>,
}
// SAFETY: same ownership as Lua. The state can be moved to another
// thread. Entering the C interpreter always takes an exclusive borrow.
unsafe impl Send for PresentationLua {}
unsafe impl Sync for PresentationLua {}
impl Drop for PresentationLua {
    fn drop(&mut self) {
        // SAFETY: the constructor returned an owned state, closed only here.
        unsafe { super::oreo_lua_destroy(self.vm.as_ptr()) }
    }
}
impl PresentationLua {
    pub fn load(source: &str) -> Result<(Self, String), String> {
        if source.len() > 1024 * 1024 {
            return Err("presentation exceeds 1 MiB".into());
        }
        // SAFETY: ui_call does not install any imports. The callback is
        // never reachable, but has the same signature as the common VM.
        let vm = NonNull::new(unsafe { super::oreo_lua_create(super::dispatch) })
            .ok_or("UI Lua allocation failed")?;
        let mut lua = Self {
            vm,
            buffer: vec![0; 128 * 1024],
        };
        let first = lua.run(0, source, [0; 5])?;
        Ok((lua, first))
    }
    /// Widget id, item index, current value, selected object, viewer, frame.
    pub fn event(&mut self, id: &str, args: [i64; 5]) -> Result<String, String> {
        if id.len() > 96 {
            return Err("invalid widget id".into());
        }
        self.run(1, id, args)
    }
    fn run(&mut self, entry: i32, text: &str, args: [i64; 5]) -> Result<String, String> {
        self.buffer[0] = 0;
        // SAFETY: all slices remain live for the protected synchronous
        // callback. C copies at most buffer.len()-1 bytes, stores no pointer.
        let n = unsafe {
            oreo_ui_run(
                self.vm.as_ptr(),
                entry,
                text.as_ptr(),
                text.len(),
                args.as_ptr(),
                self.buffer.as_mut_ptr(),
                self.buffer.len(),
            )
        };
        if n < 0 {
            let end = self
                .buffer
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(255)
                .min(512);
            return Err(if end == 0 {
                "UI Lua error or output limit".into()
            } else {
                String::from_utf8_lossy(&self.buffer[..end]).into_owned()
            });
        }
        String::from_utf8(self.buffer[..n as usize].to_vec())
            .map_err(|_| "invalid UTF-8 in UI".into())
    }
}
