//! Windows named-pipe transport implementation.

use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
use std::path::Path;
use std::ptr::{addr_of, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE,
    ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetAce, GetAclInformation, GetLengthSid, GetTokenInformation, IsValidSid, TokenUser,
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, ReadFile, WriteFile, CREATE_NEW, FILE_ALL_ACCESS,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PeekNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::{LocalStream, PeerStatus};
use crate::ipc::identity::InstanceId;

const PIPE_PREFIX: &str = r"\\.\pipe\gevh-terminal-";
const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

struct OwnedHandle(usize);

impl OwnedHandle {
    fn new(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle as usize))
    }

    fn raw(&self) -> HANDLE {
        self.0 as HANDLE
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is uniquely owned and closed once.
        unsafe {
            CloseHandle(self.raw());
        }
    }
}

// Windows handles are kernel object references; closing is owned by Drop and
// CancelIoEx/overlapped operations are safe to invoke from another thread.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

struct LocalMemory(*mut c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: LocalMemory only wraps LocalAlloc/LocalFree compatible memory.
            unsafe {
                LocalFree(self.0 as HLOCAL);
            }
        }
    }
}

use std::sync::OnceLock;

#[derive(Clone)]
struct OwnedSid {
    words: Vec<usize>,
}

impl OwnedSid {
    fn from_sid(sid: PSID) -> io::Result<Self> {
        if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "token user SID is invalid",
            ));
        }
        let length = unsafe { GetLengthSid(sid) } as usize;
        if length == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "token user SID has zero length",
            ));
        }
        let words = length.div_ceil(size_of::<usize>());
        let mut storage = vec![0usize; words];
        // SAFETY: storage has at least `length` writable bytes and sid is valid.
        unsafe {
            std::ptr::copy_nonoverlapping(
                sid as *const u8,
                storage.as_mut_ptr() as *mut u8,
                length,
            );
        }
        let _ = length;
        Ok(Self { words: storage })
    }

    fn as_ptr(&self) -> PSID {
        self.words.as_ptr() as PSID
    }
}

fn read_user_sid() -> io::Result<OwnedSid> {
    let mut token: HANDLE = null_mut();
    // SAFETY: token is written on success; GetCurrentProcess is a pseudo-handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = OwnedHandle::new(token)?;
    let mut needed = 0u32;
    // SAFETY: null buffer/zero length queries required size.
    let result = unsafe { GetTokenInformation(token.raw(), TokenUser, null_mut(), 0, &mut needed) };
    if result == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_INSUFFICIENT_BUFFER {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
    }
    if needed == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "token user query returned zero length",
        ));
    }
    let words = (needed as usize).div_ceil(size_of::<usize>());
    let mut buffer = vec![0usize; words];
    let mut returned = 0u32;
    // SAFETY: buffer is aligned and at least `needed` bytes.
    let result = unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            buffer.as_mut_ptr() as *mut c_void,
            (buffer.len() * size_of::<usize>()) as u32,
            &mut returned,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    if returned as usize > buffer.len() * size_of::<usize>() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "token user buffer length mismatch",
        ));
    }
    // SAFETY: GetTokenInformation filled a TOKEN_USER at the buffer start.
    let token_user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
    OwnedSid::from_sid(token_user.User.Sid)
}

fn current_user_sid() -> io::Result<OwnedSid> {
    static SID: OnceLock<Result<OwnedSid, String>> = OnceLock::new();
    match SID.get_or_init(|| read_user_sid().map_err(|error| error.to_string())) {
        Ok(sid) => Ok(sid.clone()),
        Err(message) => Err(io::Error::other(message.clone())),
    }
}

fn current_user_sid_string(sid: &OwnedSid) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: sid is valid and text is freed below.
    if unsafe { ConvertSidToStringSidW(sid.as_ptr(), &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut length = 0usize;
    // SAFETY: text is a null-terminated string allocated by the API.
    unsafe {
        while *text.add(length) != 0 {
            length += 1;
        }
    }
    // SAFETY: scanned the null-terminated string above.
    let slice = unsafe { std::slice::from_raw_parts(text, length) };
    let result = String::from_utf16(slice)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
    // SAFETY: text came from ConvertSidToStringSidW and is LocalFree compatible.
    unsafe {
        LocalFree(text as HLOCAL);
    }
    result
}

fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn convert_sddl(sddl: &str) -> io::Result<LocalMemory> {
    let wide = to_wide(sddl);
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: wide is null-terminated and descriptor is freed by LocalMemory.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(LocalMemory(descriptor))
}

fn private_sddl(sid_string: &str) -> String {
    format!("O:{sid_string}D:P(A;;GA;;;{sid_string})")
}

fn private_security_descriptor() -> io::Result<LocalMemory> {
    let sid = current_user_sid()?;
    let sid_string = current_user_sid_string(&sid)?;
    convert_sddl(&private_sddl(&sid_string))
}

fn security_attributes(descriptor: &LocalMemory) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    }
}

fn path_to_wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn create_owned_directory(path: &Path) -> io::Result<()> {
    let descriptor = private_security_descriptor()?;
    let attributes = security_attributes(&descriptor);
    let wide = path_to_wide(path);
    // SAFETY: wide is null-terminated and descriptor stays alive for the call.
    if unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn create_owned_directory_all(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    let mut missing = Vec::new();
    let mut current = path.as_path();
    loop {
        match fs::symlink_metadata(current) {
            Ok(metadata) => {
                if !metadata.is_dir() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("{} is not a directory", current.display()),
                    ));
                }
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(current.to_path_buf());
                let Some(parent) = current.parent() else {
                    break;
                };
                if parent.as_os_str().is_empty() || parent == current {
                    break;
                }
                current = parent;
            }
            Err(error) => return Err(error),
        }
    }
    for directory in missing.into_iter().rev() {
        match create_owned_directory(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn create_owned_file_new(path: &Path, read: bool, write: bool) -> io::Result<File> {
    let descriptor = private_security_descriptor()?;
    let attributes = security_attributes(&descriptor);
    let wide = path_to_wide(path);
    let mut access = 0u32;
    if read {
        access |= GENERIC_READ;
    }
    if write {
        access |= GENERIC_WRITE;
    }
    // SAFETY: wide is null-terminated, descriptor is valid, and the returned
    // handle is uniquely owned by the resulting File.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW returned a valid handle not owned elsewhere.
    Ok(unsafe { File::from_raw_handle(handle as RawHandle) })
}

fn create_pipe_instance(
    pipe_name: &str,
    first_instance: bool,
    max_instances: u32,
    sid: &OwnedSid,
    sid_string: &str,
) -> io::Result<OwnedHandle> {
    let descriptor = convert_sddl(&private_sddl(sid_string))?;
    let attributes = security_attributes(&descriptor);
    let name = to_wide(pipe_name);
    let open_mode = PIPE_ACCESS_DUPLEX
        | FILE_FLAG_OVERLAPPED
        | if first_instance {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: all pointers are valid for the call and Windows copies the descriptor.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            pipe_mode,
            max_instances.max(1),
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            0,
            &attributes,
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let handle = OwnedHandle::new(handle)?;
    verify_pipe_policy(&handle, sid)?;
    Ok(handle)
}

fn verify_handle_owner(handle: HANDLE, sid: &OwnedSid) -> io::Result<()> {
    let mut owner: PSID = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: handles and output pointers are valid; descriptor is freed by guard.
    let result = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let _descriptor = LocalMemory(descriptor);
    if owner.is_null() || unsafe { IsValidSid(owner) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file owner is unavailable",
        ));
    }
    if unsafe { EqualSid(owner, sid.as_ptr()) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "path is not owned by the current user",
        ));
    }
    Ok(())
}

fn verify_pipe_policy(handle: &OwnedHandle, sid: &OwnedSid) -> io::Result<()> {
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: output pointers are valid and descriptor is freed by LocalMemory.
    let result = unsafe {
        GetSecurityInfo(
            handle.raw(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let _descriptor = LocalMemory(descriptor);
    if owner.is_null() || unsafe { IsValidSid(owner) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe owner is unavailable",
        ));
    }
    if unsafe { EqualSid(owner, sid.as_ptr()) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe is not owned by the current user",
        ));
    }
    if dacl.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe has no explicit DACL",
        ));
    }
    let mut size_info: ACL_SIZE_INFORMATION = unsafe { zeroed() };
    // SAFETY: dacl is valid and size_info is sized for AclSizeInformation.
    if unsafe {
        GetAclInformation(
            dacl,
            &mut size_info as *mut _ as *mut c_void,
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            windows_sys::Win32::Security::AclSizeInformation,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if size_info.AceCount != 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe DACL must contain exactly one current-user ACE",
        ));
    }
    let mut ace_pointer: *mut c_void = null_mut();
    // SAFETY: dacl has at least one ACE and ace_pointer is written.
    if unsafe { GetAce(dacl, 0, &mut ace_pointer) } == 0 || ace_pointer.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetAce returns a valid ACE header at ace_pointer.
    let header = unsafe { &*(ace_pointer as *const ACE_HEADER) };
    if header.AceType != ACCESS_ALLOWED_ACE_TYPE || header.AceFlags != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe DACL contains an unexpected ACE type or flags",
        ));
    }
    // SAFETY: a type-0 ACE has ACCESS_ALLOWED_ACE layout.
    let ace = unsafe { &*(ace_pointer as *const ACCESS_ALLOWED_ACE) };
    let full_access = ace.Mask == windows_sys::Win32::Foundation::GENERIC_ALL
        || ace.Mask & FILE_ALL_ACCESS == FILE_ALL_ACCESS
        || ace.Mask & (GENERIC_READ | GENERIC_WRITE) == (GENERIC_READ | GENERIC_WRITE);
    if !full_access {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe DACL does not grant full same-user access",
        ));
    }
    let ace_sid = addr_of!(ace.SidStart) as PSID;
    if unsafe { EqualSid(ace_sid, sid.as_ptr()) } == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe DACL does not target the current user",
        ));
    }
    Ok(())
}

fn verify_local_client(handle: &OwnedHandle) -> io::Result<()> {
    let mut pid = 0u32;
    // SAFETY: handle is a connected server pipe handle and pid is written.
    if unsafe { GetNamedPipeClientProcessId(handle.raw(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "named pipe client has no local process id",
        ));
    }
    Ok(())
}

struct WindowsLocalStream {
    handle: OwnedHandle,
    read_event: OwnedHandle,
    write_event: OwnedHandle,
    cancelled: AtomicBool,
}

impl WindowsLocalStream {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        // SAFETY: unnamed manual-reset event with no security attributes.
        Ok(Self {
            handle,
            read_event: OwnedHandle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) })?,
            write_event: OwnedHandle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) })?,
            cancelled: AtomicBool::new(false),
        })
    }

    fn wait_milliseconds(deadline: Instant) -> io::Result<u32> {
        let remaining = super::remaining(deadline)?;
        let millis = (remaining.as_nanos().div_ceil(1_000_000)).min(u128::from(u32::MAX));
        Ok(millis.max(1) as u32)
    }

    fn begin_overlapped(event: &OwnedHandle) -> io::Result<OVERLAPPED> {
        // SAFETY: event handle is valid.
        if unsafe { ResetEvent(event.raw()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OVERLAPPED {
            hEvent: event.raw(),
            ..OVERLAPPED::default()
        })
    }

    fn complete_overlapped(
        &self,
        overlapped: &mut OVERLAPPED,
        wait_millis: u32,
    ) -> io::Result<u32> {
        if self.cancelled.load(Ordering::Acquire) {
            // Cover cancellation between the caller's initial check and
            // submission of this overlapped operation. Still reap completion.
            unsafe { CancelIoEx(self.handle.raw(), overlapped) };
        }
        // SAFETY: overlapped was passed to an overlapped operation on this handle.
        let wait = unsafe { WaitForSingleObject(overlapped.hEvent, wait_millis) };
        if wait == WAIT_OBJECT_0 {
            let mut transferred = 0u32;
            // SAFETY: overlapped belongs to this handle and completion is signaled.
            if unsafe { GetOverlappedResult(self.handle.raw(), overlapped, &mut transferred, 0) }
                != 0
            {
                return Ok(transferred);
            }
            let error = unsafe { GetLastError() };
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        if wait == WAIT_TIMEOUT {
            // SAFETY: cancellation targets the pending overlapped operation.
            unsafe {
                CancelIoEx(self.handle.raw(), overlapped);
            }
            let mut transferred = 0u32;
            // Wait for cancellation completion before the stack OVERLAPPED is
            // released so the kernel cannot write to freed memory.
            // SAFETY: GetOverlappedResult with wait=true consumes the cancellation.
            unsafe {
                GetOverlappedResult(self.handle.raw(), overlapped, &mut transferred, 1);
            }
            return Err(io::Error::new(io::ErrorKind::TimedOut, "deadline exceeded"));
        }
        // SAFETY: cancel any operation whose wait failed and reap completion.
        unsafe {
            CancelIoEx(self.handle.raw(), overlapped);
            let mut transferred = 0u32;
            GetOverlappedResult(self.handle.raw(), overlapped, &mut transferred, 1);
        }
        Err(io::Error::last_os_error())
    }

    fn check_cancelled(&self) -> io::Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "cancelled",
            ));
        }
        Ok(())
    }

    fn map_read_result(&self, result: io::Result<u32>) -> io::Result<usize> {
        match result {
            Ok(read) => Ok(read as usize),
            Err(error) => match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED) => Ok(0),
                Some(ERROR_OPERATION_ABORTED) => Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "I/O cancelled",
                )),
                _ if error.kind() == io::ErrorKind::TimedOut => Err(error),
                _ => Err(error),
            },
        }
    }

    fn map_write_error(&self, error: io::Error) -> io::Error {
        if self.cancelled.load(Ordering::Acquire) {
            return io::Error::new(io::ErrorKind::ConnectionAborted, "cancelled");
        }
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED) => {
                io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed")
            }
            Some(ERROR_OPERATION_ABORTED) => {
                io::Error::new(io::ErrorKind::ConnectionAborted, "I/O cancelled")
            }
            _ => error,
        }
    }
}

impl LocalStream for WindowsLocalStream {
    fn read(&self, buffer: &mut [u8], deadline: Instant) -> io::Result<usize> {
        self.check_cancelled()?;
        let Ok(length) = u32::try_from(buffer.len()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read buffer exceeds Windows limit",
            ));
        };
        if length == 0 {
            return Ok(0);
        }
        let wait_millis = Self::wait_milliseconds(deadline)?;
        let mut overlapped = Self::begin_overlapped(&self.read_event)?;
        let mut transferred = 0u32;
        // SAFETY: buffer and overlapped are valid for the call.
        let result = unsafe {
            ReadFile(
                self.handle.raw(),
                buffer.as_mut_ptr(),
                length,
                &mut transferred,
                &mut overlapped,
            )
        };
        if result != 0 {
            return Ok(transferred as usize);
        }
        let error = unsafe { GetLastError() };
        if error != ERROR_IO_PENDING {
            return self.map_read_result(Err(io::Error::from_raw_os_error(error as i32)));
        }
        let completed = self.complete_overlapped(&mut overlapped, wait_millis);
        self.map_read_result(completed)
    }

    fn write(&self, buffer: &[u8], deadline: Instant) -> io::Result<usize> {
        self.check_cancelled()?;
        let Ok(length) = u32::try_from(buffer.len()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "write buffer exceeds Windows limit",
            ));
        };
        if length == 0 {
            return Ok(0);
        }
        let wait_millis = Self::wait_milliseconds(deadline)?;
        let mut overlapped = Self::begin_overlapped(&self.write_event)?;
        let mut transferred = 0u32;
        // SAFETY: buffer and overlapped are valid for the call.
        let result = unsafe {
            WriteFile(
                self.handle.raw(),
                buffer.as_ptr(),
                length,
                &mut transferred,
                &mut overlapped,
            )
        };
        if result != 0 {
            return Ok(transferred as usize);
        }
        let error = unsafe { GetLastError() };
        if error != ERROR_IO_PENDING {
            return Err(self.map_write_error(io::Error::from_raw_os_error(error as i32)));
        }
        self.complete_overlapped(&mut overlapped, wait_millis)
            .map(|written| written as usize)
            .map_err(|error| self.map_write_error(error))
    }

    fn peer_status(&self) -> PeerStatus {
        if self.cancelled.load(Ordering::Acquire) {
            return PeerStatus::Closed;
        }
        let mut available = 0u32;
        // SAFETY: nullable buffer/parameters are allowed for a PeekNamedPipe query.
        let result = unsafe {
            PeekNamedPipe(
                self.handle.raw(),
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        };
        if result != 0 {
            return if available == 0 {
                PeerStatus::Open
            } else {
                PeerStatus::ExtraData
            };
        }
        let error = unsafe { GetLastError() };
        if matches!(
            error,
            ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED
        ) {
            PeerStatus::Closed
        } else {
            PeerStatus::Open
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        // SAFETY: cancelling all pending I/O on this handle is thread-safe.
        unsafe {
            CancelIoEx(self.handle.raw(), null_mut());
        }
    }
}

pub(crate) struct Acceptor {
    pipe_name: String,
    max_instances: u32,
    sid: OwnedSid,
    sid_string: String,
    stop_event: Arc<OwnedHandle>,
    listening: Option<OwnedHandle>,
    #[cfg(test)]
    busy_retries: Arc<std::sync::atomic::AtomicUsize>,
}

pub(crate) struct AcceptorWake {
    stop_event: Arc<OwnedHandle>,
}

pub(crate) fn bind(endpoint: &str, max_instances: usize) -> io::Result<(Acceptor, AcceptorWake)> {
    if !endpoint.starts_with(PIPE_PREFIX) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unexpected named-pipe endpoint",
        ));
    }
    let sid = current_user_sid()?;
    let sid_string = current_user_sid_string(&sid)?;
    // SAFETY: unnamed manual-reset event with no security attributes.
    let stop_event = OwnedHandle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) })?;
    let max_instances = u32::try_from(max_instances.max(1)).unwrap_or(255).min(255);
    let listening = create_pipe_instance(endpoint, true, max_instances, &sid, &sid_string)?;
    let stop_event = Arc::new(stop_event);
    Ok((
        Acceptor {
            pipe_name: endpoint.to_owned(),
            max_instances,
            sid,
            sid_string,
            stop_event: Arc::clone(&stop_event),
            listening: Some(listening),
            #[cfg(test)]
            busy_retries: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        },
        AcceptorWake { stop_event },
    ))
}

impl Acceptor {
    fn replace_listening(&mut self, stop: &AtomicBool) -> io::Result<bool> {
        loop {
            if stop.load(Ordering::Acquire) {
                return Ok(false);
            }
            match create_pipe_instance(
                &self.pipe_name,
                false,
                self.max_instances,
                &self.sid,
                &self.sid_string,
            ) {
                Ok(next) => {
                    self.listening = Some(next);
                    return Ok(true);
                }
                Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                    // All configured pipe instances are momentarily occupied.
                    // Keep the accepted instance open and retry for a free
                    // slot instead of stopping the listener.
                    #[cfg(test)]
                    self.busy_retries.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => return Err(error),
            }
        }
    }

    #[cfg(test)]
    fn busy_retries(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        Arc::clone(&self.busy_retries)
    }

    pub(crate) fn accept(&mut self, stop: &AtomicBool) -> io::Result<Option<Arc<dyn LocalStream>>> {
        loop {
            let Some(handle) = self.listening.take() else {
                return Err(io::Error::other("named-pipe listener is unavailable"));
            };
            if stop.load(Ordering::Acquire) {
                return Ok(None);
            }
            let event = OwnedHandle::new(unsafe { CreateEventW(null_mut(), 1, 0, null_mut()) })?;
            let mut overlapped = OVERLAPPED {
                hEvent: event.raw(),
                ..OVERLAPPED::default()
            };
            // SAFETY: event handle is valid.
            unsafe {
                ResetEvent(event.raw());
            }
            // SAFETY: handle is a listening pipe instance and overlapped is valid.
            let connected = unsafe { ConnectNamedPipe(handle.raw(), &mut overlapped) };
            let abandoned = |error: u32| {
                matches!(
                    error,
                    ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED
                )
            };
            let mut connect_error = None;
            if connected == 0 {
                let error = unsafe { GetLastError() };
                match error {
                    ERROR_IO_PENDING => {
                        let handles = [self.stop_event.raw(), event.raw()];
                        // SAFETY: handle array contains two valid event handles.
                        let wait =
                            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) };
                        if wait == WAIT_OBJECT_0 {
                            // SAFETY: cancel the pending connect before closing handle.
                            unsafe {
                                CancelIoEx(handle.raw(), &overlapped);
                                let mut transferred = 0u32;
                                GetOverlappedResult(handle.raw(), &overlapped, &mut transferred, 1);
                            }
                            return Ok(None);
                        }
                        if wait != WAIT_OBJECT_0 + 1 {
                            // SAFETY: reap pending connect before dropping overlapped.
                            unsafe {
                                CancelIoEx(handle.raw(), &overlapped);
                                let mut transferred = 0u32;
                                GetOverlappedResult(handle.raw(), &overlapped, &mut transferred, 1);
                            }
                            return Err(io::Error::last_os_error());
                        }
                        let mut transferred = 0u32;
                        // SAFETY: connect completed and overlapped belongs to handle.
                        if unsafe {
                            GetOverlappedResult(handle.raw(), &overlapped, &mut transferred, 0)
                        } == 0
                        {
                            let completion_error = unsafe { GetLastError() };
                            if completion_error != ERROR_PIPE_CONNECTED {
                                connect_error = Some(completion_error);
                            }
                        }
                    }
                    ERROR_PIPE_CONNECTED => {}
                    other => connect_error = Some(other),
                }
            }
            if let Some(error) = connect_error {
                if abandoned(error) {
                    // The client connected and vanished before the server could
                    // accept it. Replace the listening instance and continue.
                    drop(handle);
                    if !self.replace_listening(stop)? {
                        return Ok(None);
                    }
                    continue;
                }
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            if stop.load(Ordering::Acquire) {
                // SAFETY: disconnect and close the accepted instance on shutdown.
                unsafe {
                    DisconnectNamedPipe(handle.raw());
                }
                return Ok(None);
            }
            if !self.replace_listening(stop)? {
                // SAFETY: stop was requested while waiting for pipe capacity;
                // disconnect the accepted instance before closing it.
                unsafe {
                    DisconnectNamedPipe(handle.raw());
                }
                return Ok(None);
            }
            if verify_local_client(&handle).is_err() {
                // A disconnected or non-local client is rejected without
                // terminating the listener or losing the next instance.
                // SAFETY: disconnect the rejected server endpoint before close.
                unsafe {
                    DisconnectNamedPipe(handle.raw());
                }
                continue;
            }
            return Ok(Some(
                Arc::new(WindowsLocalStream::new(handle)?) as Arc<dyn LocalStream>
            ));
        }
    }
}

impl AcceptorWake {
    pub(crate) fn wake(&self) {
        // SAFETY: stop_event is a valid event handle.
        unsafe {
            SetEvent(self.stop_event.raw());
        }
    }
}

pub(crate) fn connect(endpoint: &str, deadline: Instant) -> io::Result<Arc<dyn LocalStream>> {
    if !endpoint.starts_with(PIPE_PREFIX) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unexpected named-pipe endpoint",
        ));
    }
    let name = to_wide(endpoint);
    loop {
        let remaining = super::remaining(deadline)?;
        let wait_millis = (remaining.as_nanos().div_ceil(1_000_000))
            .min(u128::from(u32::MAX))
            .max(1) as u32;
        // SAFETY: name is null-terminated; no security attributes are inherited.
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
            let handle = OwnedHandle::new(handle)?;
            return Ok(Arc::new(WindowsLocalStream::new(handle)?) as Arc<dyn LocalStream>);
        }
        let error = unsafe { GetLastError() };
        if error == ERROR_PIPE_BUSY {
            // SAFETY: name is null-terminated and timeout is bounded.
            let waited = unsafe { WaitNamedPipeW(name.as_ptr(), wait_millis) };
            if waited == 0 {
                let wait_error = unsafe { GetLastError() };
                if wait_error == ERROR_FILE_NOT_FOUND {
                    return Err(io::Error::from_raw_os_error(wait_error as i32));
                }
                if wait_error == ERROR_ACCESS_DENIED {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "named-pipe access denied",
                    ));
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "named pipe busy; connect deadline exceeded",
                    ));
                }
            }
            continue;
        }
        return Err(match error {
            ERROR_FILE_NOT_FOUND => io::Error::from_raw_os_error(error as i32),
            ERROR_ACCESS_DENIED => {
                io::Error::new(io::ErrorKind::PermissionDenied, "named-pipe access denied")
            }
            _ => io::Error::from_raw_os_error(error as i32),
        });
    }
}

pub(crate) fn endpoint_for(directory: &Path, instance_id: &InstanceId) -> io::Result<String> {
    let _ = directory;
    Ok(format!("{PIPE_PREFIX}{instance_id}"))
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn check_plain(metadata: &fs::Metadata, path: &Path, directory: bool) -> io::Result<()> {
    if metadata.file_type().is_symlink() || is_reparse(metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is a symbolic link or reparse point", path.display()),
        ));
    }
    if directory && !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a directory", path.display()),
        ));
    }
    if !directory && !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    Ok(())
}

fn open_directory(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

pub(crate) fn validate_runtime_root(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_plain(&metadata, path, true)?;
    let handle = open_directory(path)?;
    let sid = current_user_sid()?;
    verify_handle_owner(handle.as_raw_handle() as HANDLE, &sid)
}

pub(crate) fn validate_private_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_plain(&metadata, path, true)?;
    let handle = open_directory(path)?;
    let sid = current_user_sid()?;
    verify_handle_owner(handle.as_raw_handle() as HANDLE, &sid)
}

pub(crate) fn validate_owned_regular_file(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    check_plain(&metadata, path, false)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let sid = current_user_sid()?;
    verify_handle_owner(file.as_raw_handle() as HANDLE, &sid)
}

pub(crate) fn validate_private_file(
    path: &Path,
    file: &File,
    metadata: &fs::Metadata,
) -> io::Result<()> {
    check_plain(metadata, path, false)?;
    let sid = current_user_sid()?;
    verify_handle_owner(file.as_raw_handle() as HANDLE, &sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_pipe_policy_is_explicit_and_verified() {
        let sid = current_user_sid().expect("current user sid");
        let sid_string = current_user_sid_string(&sid).expect("sid string");
        let name = format!("{PIPE_PREFIX}selftest-{}", InstanceId::generate());
        let explicit = create_pipe_instance(&name, true, 2, &sid, &sid_string)
            .expect("explicit-security pipe");
        verify_pipe_policy(&explicit, &sid).expect("explicit DACL verifies");

        let default_name = format!("{PIPE_PREFIX}selftest-default-{}", InstanceId::generate());
        let wide = to_wide(&default_name);
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                2,
                4096,
                4096,
                0,
                null_mut(),
            )
        };
        assert!(!handle.is_null() && handle != INVALID_HANDLE_VALUE);
        let default_handle = OwnedHandle::new(handle).expect("default pipe handle");
        assert!(
            verify_pipe_policy(&default_handle, &sid).is_err(),
            "default pipe DACL must not satisfy the explicit same-user policy check"
        );

        // Other SIDs, including BUILTIN\Administrators, fail verification
        // against the explicit pipe's owner, DACL and ACE.
        for sid_text in ["S-1-5-18", "S-1-5-32-544"] {
            let other_name = to_wide(sid_text);
            let mut other_sid: PSID = null_mut();
            assert_ne!(
                unsafe {
                    windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW(
                        other_name.as_ptr(),
                        &mut other_sid,
                    )
                },
                0
            );
            let other = OwnedSid::from_sid(other_sid).expect("convert SID");
            unsafe {
                LocalFree(other_sid as HLOCAL);
            }
            assert!(
                verify_pipe_policy(&explicit, &other).is_err(),
                "DACL must reject {sid_text}"
            );
        }
    }

    #[test]
    fn pipe_busy_during_listener_replacement_recovers() {
        use std::thread;

        let endpoint = format!("{PIPE_PREFIX}selftest-busy-{}", InstanceId::generate());
        let stop = AtomicBool::new(false);
        let (mut acceptor, _wake) = bind(&endpoint, 2).expect("bind saturated test pipe");
        let next_deadline = || Instant::now() + Duration::from_secs(2);

        // First accept leaves the accepted instance plus one replacement
        // listening instance, filling both allowed pipe instances.
        let client1 = connect(&endpoint, next_deadline()).expect("first client");
        let server1 = acceptor
            .accept(&stop)
            .expect("first accept")
            .expect("first server stream");
        let client2 = connect(&endpoint, next_deadline()).expect("second client");

        // Accepting the second connection must try to create a third pipe
        // instance while both slots are occupied, hit ERROR_PIPE_BUSY, and wait
        // for an existing instance to close instead of stopping the listener.
        let retries = acceptor.busy_retries();
        let (observed_tx, observed_rx) = std::sync::mpsc::channel();
        let release = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            while retries.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
            }
            let _ = observed_tx.send(retries.load(Ordering::Relaxed) > 0);
            drop(server1);
        });
        let accepted2 = acceptor
            .accept(&stop)
            .expect("second accept must recover from pipe busy")
            .expect("second server stream");
        assert!(
            observed_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("accept did not encounter saturated pipe instances"),
            "second accept did not exercise transient ERROR_PIPE_BUSY"
        );
        release.join().expect("release thread");
        assert!(
            connect(&endpoint, next_deadline()).is_ok(),
            "listener did not retain a connectable replacement instance"
        );

        drop(accepted2);
        drop(client2);
        drop(client1);
    }

    #[test]
    fn owned_directory_and_file_creation_explicitly_set_current_user_owner() {
        let base = crate::temp::TestDir::new("win-owned-objects");
        let directory = base.path().join("owned");
        create_owned_directory(&directory).expect("create owned directory");
        validate_private_directory(&directory).expect("directory owner verifies");
        let path = directory.join("owned.txt");
        let file = create_owned_file_new(&path, true, true).expect("create owned file");
        let metadata = file.metadata().expect("owned file metadata");
        validate_private_file(&path, &file, &metadata).expect("file owner verifies");
    }
}
