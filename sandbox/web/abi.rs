//! Shared import-free browser worker ABI.
use super::*;
use std::cell::RefCell;
#[derive(Default)]
struct State {
    host: Host,
    slots: [Vec<u8>; 3],
    output: Vec<u8>,
}
thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}
// Each buffer belongs to this instance. JS must copy bytes before the
// next call, which may grow linear memory. No host-provided pointer is used.
#[no_mangle]
pub extern "C" fn ink_reserve(index: usize, len: usize) -> usize {
    if index >= CAP.len() || len > CAP[index] {
        return 0;
    }
    STATE.with(|s| {
        let mut state = s.borrow_mut();
        let bytes = &mut state.slots[index];
        bytes.clear();
        if bytes.try_reserve_exact(len).is_err() {
            return 0;
        }
        bytes.resize(len, 0);
        bytes.as_mut_ptr() as usize
    })
}
#[no_mangle]
pub extern "C" fn ink_dispatch(now: u64) -> u32 {
    STATE.with(|s| {
        let mut state = s.borrow_mut();
        let State {
            host,
            slots,
            output,
        } = &mut *state;
        let (kind, value) = match host.handle(&slots[0], &slots[1], &slots[2], now) {
            Ok(Reply::Json(bytes)) => (1, bytes),
            Ok(Reply::Save(bytes)) => (2, bytes),
            Err(e) => (0, e.chars().take(4096).collect::<String>().into_bytes()),
        };
        for buf in slots {
            if buf.capacity() > 1 << 20 {
                *buf = Vec::new()
            } else {
                buf.clear()
            }
        }
        *output = value;
        kind
    })
}
#[no_mangle]
pub extern "C" fn ink_response_ptr() -> usize {
    STATE.with(|s| s.borrow().output.as_ptr() as usize)
}
#[no_mangle]
pub extern "C" fn ink_response_len() -> usize {
    STATE.with(|s| s.borrow().output.len())
}
