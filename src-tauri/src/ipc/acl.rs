//! Named-pipe creation with an owner-only DACL.
//!
//! Trust model (docs/AGENT-NATIVE.md): the pipe admits processes
//! running as the same user in the same session. That is not agent
//! identity authentication; any same-user process can connect. The
//! boundary that matters is the protocol itself: read-only methods,
//! no emergency-unlock or injection surface at any privilege.

use std::ffi::c_void;
use std::io;
use windows_sys::Win32::Foundation::{GetLastError, LocalFree, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

/// SDDL: protected DACL, generic-all for the object owner only.
/// No entry for Everyone, Authenticated Users, or SYSTEM beyond what
/// the owner token already grants; other local users get nothing.
const OWNER_ONLY_SDDL: &str = "D:P(A;;GA;;;OW)";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Create one pipe instance. `first` adds FILE_FLAG_FIRST_PIPE_INSTANCE
/// so a pre-created squatting pipe is detected instead of silently
/// sharing the name; later instances omit it.
pub fn create_named_pipe(name: &str, first: bool) -> io::Result<HANDLE> {
    let name_w = wide(name);
    let sddl_w = wide(OWNER_ONLY_SDDL);
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: sddl_w is NUL-terminated; descriptor is a valid out
    // pointer. The returned descriptor is freed with LocalFree below
    // on every path after a successful conversion.
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if converted == 0 || descriptor.is_null() {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor as *mut c_void,
        bInheritHandle: 0,
    };
    let open_mode = PIPE_ACCESS_DUPLEX
        | if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: name_w is NUL-terminated; attributes points at a live
    // SECURITY_ATTRIBUTES whose descriptor stays valid for the call.
    // The kernel copies the descriptor, so freeing it afterwards is
    // the documented pattern.
    let handle = unsafe {
        CreateNamedPipeW(
            name_w.as_ptr(),
            open_mode,
            pipe_mode,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            &attributes,
        )
    };
    // SAFETY: descriptor came from the conversion call above.
    unsafe {
        LocalFree(descriptor as _);
    }
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: reading the thread-local last-error after a failed
        // Win32 call on this thread.
        let code = unsafe { GetLastError() };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(handle)
}

/// Session id of this process, for the per-session pipe name.
pub fn current_session_id() -> u32 {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut session: u32 = 0;
    // SAFETY: plain Win32 query; `session` is a valid out pointer.
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    if ok == 0 {
        0
    } else {
        session
    }
}
