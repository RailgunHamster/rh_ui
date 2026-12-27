//! The plugin uses upstream Cordis ABI v2. A borrowed slice never escapes call().
use crate::{MAX_INPUT, SERVICE, Screens};
use rh_cordis_abi::{ABI_V2, HandoverV2, HostV2, PluginV2, Slice, Write};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
};

type Instance = Mutex<Screens>;

unsafe extern "C" fn start(
    _: *mut c_void,
    host: *const HostV2,
    out: *mut *mut c_void,
    handover: *mut HandoverV2,
) -> i32 {
    if host.is_null() || out.is_null() || handover.is_null() {
        return -1;
    }
    // SAFETY: the host guarantees the Cordis v2 table and both outputs live through start.
    unsafe {
        if (*host).abi_version != ABI_V2 || ((*host).struct_size as usize) < size_of::<HostV2>() {
            return -1;
        }
        *handover = HandoverV2::default();
        *out = Box::into_raw(Box::<Instance>::default()).cast();
    }
    0
}

unsafe extern "C" fn call(
    ptr: *mut c_void,
    id: Slice,
    input: Slice,
    write: Write,
    out: *mut c_void,
) -> i32 {
    if ptr.is_null()
        || id.ptr.is_null()
        || id.len != SERVICE.len()
        || input.len > MAX_INPUT
        || input.ptr.is_null()
    {
        return -1;
    }
    // SAFETY: the host keeps buffers alive for this call and cannot stop an active instance.
    let (service, bytes, state) = unsafe {
        (
            std::slice::from_raw_parts(id.ptr, id.len),
            std::slice::from_raw_parts(input.ptr, input.len),
            &*ptr.cast::<Instance>(),
        )
    };
    if service != SERVICE.as_bytes() {
        return -1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        state
            .lock()
            .map_err(|_| "instance unavailable".to_string())?
            .request(bytes)
    }));
    // Never call a host callback while holding the screens lock.
    let response = match result {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => serde_json::json!({"error":e}).to_string().into_bytes(),
        Err(_) => return -1,
    };
    unsafe { write(out, Slice::new(&response)) }
}

unsafe extern "C" fn stop(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: exactly one stop follows each successful start, after all calls complete.
        drop(unsafe { Box::from_raw(ptr.cast::<Instance>()) });
    }
}

const MANIFEST: &str = concat!(
    r#"{"id":"rh.ui","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#"","provides":[{"id":"ui.screen.v1","version":"1.0.0"}]}"#
);
struct Descriptor(PluginV2);
// SAFETY: immutable static descriptor points only to static bytes and functions.
unsafe impl Sync for Descriptor {}
static API: Descriptor = Descriptor(PluginV2 {
    abi_version: ABI_V2,
    struct_size: size_of::<PluginV2>() as u32,
    manifest: Slice {
        ptr: MANIFEST.as_ptr(),
        len: MANIFEST.len(),
    },
    user: std::ptr::null_mut(),
    start: Some(start),
    call: Some(call),
    stop: Some(stop),
    release: None,
});

#[unsafe(no_mangle)]
pub extern "C" fn cordis_plugin_v2() -> *const PluginV2 {
    &API.0
}

#[cfg(test)]
#[test]
fn native_screens_can_be_serialized_across_host_threads() {
    fn is_send<T: Send>() {}
    is_send::<Screens>();
}
