use std::path::PathBuf;

use crate::core::types::ElevationMode;

pub const WORKER_FLAG: &str = "--elevated-worker";

#[derive(Debug)]
pub struct WorkerArgs {
    pub pipe_name: String,
    pub parent_pid: u32,
    pub token_file: PathBuf,
    pub ttl_secs: u64,
    pub mode: ElevationMode,
    pub client_sid: Option<String>,
}

/// Checks CLI args before Tauri boots. Returns `Some(exit_code)` if invoked as worker.
pub fn maybe_run_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if !args.iter().any(|a| a == WORKER_FLAG) {
        return None;
    }
    match parse_args(&args).and_then(run_worker) {
        Ok(()) => Some(0),
        Err(msg) => {
            eprintln!("[pc-control-worker] error: {msg}");
            Some(1)
        }
    }
}

fn parse_args(args: &[String]) -> Result<WorkerArgs, String> {
    let mut pipe_name = None;
    let mut parent_pid = None;
    let mut token_file = None;
    let mut ttl_secs = 300u64;
    let mut mode = ElevationMode::Window;
    let mut client_sid = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            WORKER_FLAG => i += 1,
            "--pipe" => {
                pipe_name = args.get(i + 1).cloned();
                i += 2;
            }
            "--parent-pid" => {
                parent_pid = args.get(i + 1).and_then(|s| s.parse::<u32>().ok());
                i += 2;
            }
            "--token-file" => {
                token_file = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--ttl-secs" => {
                ttl_secs = args
                    .get(i + 1)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(300)
                    .clamp(30, 1800);
                i += 2;
            }
            "--mode" => {
                mode = args
                    .get(i + 1)
                    .map(|s| ElevationMode::from_str_lossy(s))
                    .unwrap_or(ElevationMode::Window);
                i += 2;
            }
            "--client-sid" => {
                client_sid = args.get(i + 1).cloned();
                i += 2;
            }
            _ => i += 1,
        }
    }

    let pipe_name = pipe_name.ok_or("missing --pipe")?;
    if !pipe_name.starts_with(r"\\.\pipe\pc-control-elev-") {
        return Err("invalid pipe prefix".into());
    }
    let parent_pid = parent_pid.ok_or("missing --parent-pid")?;
    let token_file = token_file.ok_or("missing --token-file")?;

    Ok(WorkerArgs {
        pipe_name,
        parent_pid,
        token_file,
        ttl_secs,
        mode,
        client_sid,
    })
}

fn read_and_burn_token(path: &PathBuf) -> Result<String, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("failed to read token file: {e}"))?;
    // Overwrite then remove the single-use bootstrap token file immediately.
    let _ = std::fs::write(path, "0".repeat(raw.len().max(64)));
    let _ = std::fs::remove_file(path);
    let token = raw.trim().to_string();
    if token.len() < 32 {
        return Err("invalid token length".into());
    }
    Ok(token)
}

#[cfg(windows)]
fn run_worker(args: WorkerArgs) -> Result<(), String> {
    use std::mem::{size_of, zeroed};
    use std::time::{Duration, Instant};

    use serde_json::json;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE,
        HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, OpenProcess, ResetEvent, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    use crate::core::system_info;
    use crate::elevation::dispatch_elevated_command;
    use crate::elevation::protocol::{
        encode_frame, is_valid_sid_string, token_matches, validate_frame_len, WorkerPayload,
        WorkerRequest, WorkerResponse,
    };

    let token = read_and_burn_token(&args.token_file)?;

    if !system_info::is_current_process_elevated() {
        return Err("worker must execute with an elevated administrator token".into());
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

    // Monitor parent process so we never leave an orphaned elevated worker behind.
    let parent_handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, args.parent_pid) }
        .map_err(|e| format!("failed to open parent process {}: {e}", args.parent_pid))?;

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0 .0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
    let _parent_guard = HandleGuard(parent_handle);

    // Restrict pipe DACL to SYSTEM, Builtin Administrators, and explicitly validated caller SID.
    let sddl = match args.client_sid.as_deref() {
        Some(sid) if is_valid_sid_string(sid) => {
            format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;{sid})")
        }
        _ => "D:(A;;GA;;;SY)(A;;GA;;;BA)".to_string(),
    };
    let sddl_w = to_wide(&sddl);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| format!("failed to construct pipe security descriptor: {e}"))?;

    struct SdGuard(PSECURITY_DESCRIPTOR);
    impl Drop for SdGuard {
        fn drop(&mut self) {
            if !self.0 .0.is_null() {
                unsafe {
                    let _ = LocalFree(HLOCAL(self.0 .0));
                }
            }
        }
    }
    let _sd_guard = SdGuard(sd);

    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };

    let pipe_w = to_wide(&args.pipe_name);
    let pipe = unsafe {
        CreateNamedPipeW(
            PCWSTR(pipe_w.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64 * 1024,
            64 * 1024,
            5_000,
            Some(&sa),
        )
    };
    if pipe == INVALID_HANDLE_VALUE {
        return Err(format!("CreateNamedPipeW failed: {:?}", unsafe {
            GetLastError()
        }));
    }
    let _pipe_guard = HandleGuard(pipe);

    let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
        .map_err(|e| format!("CreateEventW failed: {e}"))?;
    let _event_guard = HandleGuard(event);

    let ttl = Duration::from_secs(args.ttl_secs);
    let mut last_activity = Instant::now();
    let mut actions_executed = 0u64;
    let self_pid = std::process::id();

    let parent_alive = || -> bool {
        unsafe { WaitForSingleObject(parent_handle, 0) != WAIT_OBJECT_0 }
    };

    let read_exact_timeout = |buf: &mut [u8], timeout_ms: u32| -> Result<(), String> {
        let mut offset = 0;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        while offset < buf.len() {
            let rem = deadline
                .checked_duration_since(Instant::now())
                .ok_or("pipe read timeout")?;
            unsafe {
                let _ = ResetEvent(event);
            }
            let mut ov: OVERLAPPED = unsafe { zeroed() };
            ov.hEvent = event;
            let res = unsafe { ReadFile(pipe, Some(&mut buf[offset..]), None, Some(&mut ov)) };
            if let Err(err) = res {
                if err.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(format!("ReadFile error: {err}"));
                }
                let wait = unsafe { WaitForSingleObject(event, rem.as_millis().max(1) as u32) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(pipe, Some(&ov));
                    }
                    return Err("pipe read timeout".into());
                }
            }
            let mut n = 0u32;
            unsafe { GetOverlappedResult(pipe, &ov, &mut n, true) }
                .map_err(|e| format!("GetOverlappedResult(read): {e}"))?;
            if n == 0 {
                return Err("client closed pipe".into());
            }
            offset += n as usize;
        }
        Ok(())
    };

    let write_all_timeout = |buf: &[u8], timeout_ms: u32| -> Result<(), String> {
        let mut offset = 0;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        while offset < buf.len() {
            let rem = deadline
                .checked_duration_since(Instant::now())
                .ok_or("pipe write timeout")?;
            unsafe {
                let _ = ResetEvent(event);
            }
            let mut ov: OVERLAPPED = unsafe { zeroed() };
            ov.hEvent = event;
            let res = unsafe { WriteFile(pipe, Some(&buf[offset..]), None, Some(&mut ov)) };
            if let Err(err) = res {
                if err.code() != ERROR_IO_PENDING.to_hresult() {
                    return Err(format!("WriteFile error: {err}"));
                }
                let wait = unsafe { WaitForSingleObject(event, rem.as_millis().max(1) as u32) };
                if wait != WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(pipe, Some(&ov));
                    }
                    return Err("pipe write timeout".into());
                }
            }
            let mut n = 0u32;
            unsafe { GetOverlappedResult(pipe, &ov, &mut n, true) }
                .map_err(|e| format!("GetOverlappedResult(write): {e}"))?;
            if n == 0 {
                return Err("zero-byte pipe write".into());
            }
            offset += n as usize;
        }
        unsafe {
            let _ = FlushFileBuffers(pipe);
        }
        Ok(())
    };

    loop {
        if !parent_alive() || last_activity.elapsed() >= ttl {
            break;
        }

        unsafe {
            let _ = ResetEvent(event);
        }
        let mut ov: OVERLAPPED = unsafe { zeroed() };
        ov.hEvent = event;

        let mut connected = false;
        match unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) } {
            Ok(()) => connected = true,
            Err(err) => {
                if err.code() == ERROR_PIPE_CONNECTED.to_hresult() {
                    connected = true;
                } else if err.code() == ERROR_IO_PENDING.to_hresult() {
                    loop {
                        let wait = unsafe { WaitForSingleObject(event, 400) };
                        if wait == WAIT_OBJECT_0 {
                            let mut transferred = 0u32;
                            if unsafe { GetOverlappedResult(pipe, &ov, &mut transferred, false) }
                                .is_ok()
                            {
                                connected = true;
                            }
                            break;
                        }
                        if !parent_alive() || last_activity.elapsed() >= ttl {
                            unsafe {
                                let _ = CancelIoEx(pipe, Some(&ov));
                            }
                            return Ok(());
                        }
                    }
                } else {
                    return Err(format!("ConnectNamedPipe failed: {err}"));
                }
            }
        }

        if !connected {
            continue;
        }

        let mut should_exit = false;

        // Verify connected peer PID matches spawning parent PID.
        let mut client_pid = 0u32;
        let pid_ok = unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid) }.is_ok()
            && client_pid == args.parent_pid;

        if pid_ok {
            let mut len_buf = [0u8; 4];
            if read_exact_timeout(&mut len_buf, 5_000).is_ok() {
                let raw_len = u32::from_le_bytes(len_buf);
                if let Ok(n) = validate_frame_len(raw_len) {
                    let mut body = vec![0u8; n];
                    if read_exact_timeout(&mut body, 10_000).is_ok() {
                        let resp = match serde_json::from_slice::<WorkerRequest>(&body) {
                            Ok(req) if token_matches(&req.token, &token) => match req.payload {
                                WorkerPayload::Status => WorkerResponse {
                                    ok: true,
                                    data: Some(json!({
                                        "mode": args.mode.as_str(),
                                        "ttlSecs": args.ttl_secs,
                                        "remainingSecs": ttl
                                            .saturating_sub(last_activity.elapsed())
                                            .as_secs(),
                                    })),
                                    error: None,
                                    pid: self_pid,
                                    is_elevated: true,
                                    actions_executed,
                                },
                                WorkerPayload::Shutdown => {
                                    should_exit = true;
                                    WorkerResponse {
                                        ok: true,
                                        data: Some(json!({ "shutdown": true })),
                                        error: None,
                                        pid: self_pid,
                                        is_elevated: true,
                                        actions_executed,
                                    }
                                }
                                WorkerPayload::Execute { command } => {
                                    last_activity = Instant::now();
                                    actions_executed += 1;
                                    if args.mode == ElevationMode::Single {
                                        should_exit = true;
                                    }
                                    match dispatch_elevated_command(command) {
                                        Ok(data) => WorkerResponse {
                                            ok: true,
                                            data: Some(data),
                                            error: None,
                                            pid: self_pid,
                                            is_elevated: true,
                                            actions_executed,
                                        },
                                        Err(err) => WorkerResponse {
                                            ok: false,
                                            data: None,
                                            error: Some(err.to_string()),
                                            pid: self_pid,
                                            is_elevated: true,
                                            actions_executed,
                                        },
                                    }
                                }
                            },
                            Ok(_) => WorkerResponse {
                                ok: false,
                                data: None,
                                error: Some("unauthorized session token".into()),
                                pid: self_pid,
                                is_elevated: true,
                                actions_executed,
                            },
                            Err(err) => WorkerResponse {
                                ok: false,
                                data: None,
                                error: Some(format!("malformed request: {err}")),
                                pid: self_pid,
                                is_elevated: true,
                                actions_executed,
                            },
                        };

                        if let Ok(encoded) = encode_frame(&resp) {
                            let _ = write_all_timeout(&encoded, 5_000);
                        }
                    }
                }
            }
        }

        unsafe {
            let _ = DisconnectNamedPipe(pipe);
        }

        if should_exit {
            break;
        }
    }

    Ok(())
}

#[cfg(not(windows))]
fn run_worker(_args: WorkerArgs) -> Result<(), String> {
    Err("elevated worker is only supported on Windows".into())
}
