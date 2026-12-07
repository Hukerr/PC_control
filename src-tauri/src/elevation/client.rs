use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

use crate::core::actions::ElevatedExecutor;
use crate::core::error::{AppError, AppResult};
use crate::core::store::Store;
use crate::core::system_info;
use crate::core::types::{ElevatedCommand, ElevationMode, ElevationStatus};
use crate::elevation::dispatch_elevated_command;
use crate::elevation::protocol::{
    encode_frame, generate_random_hex, validate_frame_len, WorkerPayload, WorkerRequest,
    WorkerResponse,
};
use crate::elevation::worker::WORKER_FLAG;

struct ActiveSession {
    pipe_name: String,
    token: String,
    worker_pid: u32,
    mode: ElevationMode,
    ttl_secs: u64,
    last_used: Instant,
    actions_executed: u64,
}

impl ActiveSession {
    fn remaining_secs(&self) -> u64 {
        Duration::from_secs(self.ttl_secs)
            .saturating_sub(self.last_used.elapsed())
            .as_secs()
    }

    fn is_expired(&self) -> bool {
        self.last_used.elapsed() >= Duration::from_secs(self.ttl_secs)
    }
}

pub struct ElevationManager {
    store: Arc<Store>,
    run_dir: PathBuf,
    session: Mutex<Option<ActiveSession>>,
}

impl ElevationManager {
    pub fn new(store: Arc<Store>, run_dir: PathBuf) -> Self {
        Self {
            store,
            run_dir,
            session: Mutex::new(None),
        }
    }

    pub fn status(&self) -> ElevationStatus {
        let settings = self.store.get_settings().unwrap_or_default();
        let self_elev = system_info::is_current_process_elevated();
        if self_elev {
            return ElevationStatus {
                active: true,
                is_self_elevated: true,
                mode: settings.elevation_mode,
                ttl_secs: settings.elevation_ttl_secs,
                remaining_secs: settings.elevation_ttl_secs,
                worker_pid: Some(std::process::id()),
                actions_executed: 0,
            };
        }

        let mut guard = self.session.lock();
        if let Some(sess) = guard.as_ref() {
            if sess.is_expired() {
                *guard = None;
            } else {
                return ElevationStatus {
                    active: true,
                    is_self_elevated: false,
                    mode: sess.mode,
                    ttl_secs: sess.ttl_secs,
                    remaining_secs: sess.remaining_secs(),
                    worker_pid: Some(sess.worker_pid),
                    actions_executed: sess.actions_executed,
                };
            }
        }

        ElevationStatus {
            active: false,
            is_self_elevated: false,
            mode: settings.elevation_mode,
            ttl_secs: settings.elevation_ttl_secs,
            remaining_secs: 0,
            worker_pid: None,
            actions_executed: 0,
        }
    }

    /// Proactively opens a short-lived elevated worker session (triggers UAC once).
    pub fn unlock(&self) -> AppResult<ElevationStatus> {
        if system_info::is_current_process_elevated() {
            return Ok(self.status());
        }
        let settings = self.store.get_settings().unwrap_or_default();
        let mut guard = self.session.lock();
        if let Some(sess) = guard.as_mut() {
            if !sess.is_expired() {
                if send_request(&sess.pipe_name, &sess.token, WorkerPayload::Status).is_ok() {
                    drop(guard);
                    return Ok(self.status());
                }
            }
            *guard = None;
        }
        let sess = spawn_worker(&self.run_dir, settings.elevation_mode, settings.elevation_ttl_secs)?;
        *guard = Some(sess);
        drop(guard);
        Ok(self.status())
    }

    /// Immediately shuts down any active elevated worker and discards its session token.
    pub fn lock(&self) -> ElevationStatus {
        let mut guard = self.session.lock();
        if let Some(sess) = guard.take() {
            let _ = send_request(&sess.pipe_name, &sess.token, WorkerPayload::Shutdown);
        }
        drop(guard);
        self.status()
    }
}

impl ElevatedExecutor for ElevationManager {
    fn execute(&self, cmd: ElevatedCommand) -> AppResult<Value> {
        if system_info::is_current_process_elevated() {
            return dispatch_elevated_command(cmd);
        }

        let settings = self.store.get_settings().unwrap_or_default();
        let mut guard = self.session.lock();

        // Reuse live window session when available and mode matches.
        let need_spawn = match guard.as_ref() {
            Some(sess) if !sess.is_expired() && sess.mode == settings.elevation_mode => false,
            Some(stale) => {
                let _ = send_request(&stale.pipe_name, &stale.token, WorkerPayload::Shutdown);
                *guard = None;
                true
            }
            None => true,
        };

        if need_spawn {
            let sess =
                spawn_worker(&self.run_dir, settings.elevation_mode, settings.elevation_ttl_secs)?;
            *guard = Some(sess);
        }

        let resp = {
            let sess = guard.as_ref().expect("session just initialized");
            match send_request(
                &sess.pipe_name,
                &sess.token,
                WorkerPayload::Execute {
                    command: cmd.clone(),
                },
            ) {
                Ok(r) => r,
                Err(_) if !need_spawn => {
                    // Worker may have timed out or exited between calls; respawn once.
                    let fresh = spawn_worker(
                        &self.run_dir,
                        settings.elevation_mode,
                        settings.elevation_ttl_secs,
                    )?;
                    let r = send_request(
                        &fresh.pipe_name,
                        &fresh.token,
                        WorkerPayload::Execute { command: cmd },
                    )?;
                    *guard = Some(fresh);
                    r
                }
                Err(e) => {
                    *guard = None;
                    return Err(e);
                }
            }
        };

        if let Some(sess) = guard.as_mut() {
            sess.last_used = Instant::now();
            sess.actions_executed = resp.actions_executed;
            if sess.mode == ElevationMode::Single {
                *guard = None;
            }
        }

        if resp.ok {
            Ok(resp.data.unwrap_or(Value::Null))
        } else {
            Err(AppError::System(
                resp.error
                    .unwrap_or_else(|| "提权操作返回未知错误".to_string()),
            ))
        }
    }
}

impl Drop for ElevationManager {
    fn drop(&mut self) {
        let _ = self.lock();
    }
}

#[cfg(windows)]
fn current_user_sid_string() -> Option<String> {
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return None;
        }
        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed < size_of::<TOKEN_USER>() as u32 {
            let _ = CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            needed,
            &mut needed,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return None;
        }
        let tu = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut sid_ptr = PWSTR::null();
        if ConvertSidToStringSidW(tu.User.Sid, &mut sid_ptr).is_err() || sid_ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *sid_ptr.0.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(sid_ptr.0, len);
        let result = String::from_utf16_lossy(slice);
        let _ = LocalFree(HLOCAL(sid_ptr.0.cast::<c_void>()));
        Some(result)
    }
}

#[cfg(windows)]
fn spawn_worker(
    run_dir: &PathBuf,
    mode: ElevationMode,
    ttl_secs: u64,
) -> AppResult<ActiveSession> {
    use std::mem::{size_of, zeroed};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    fs::create_dir_all(run_dir)
        .map_err(|e| AppError::ElevationIpc(format!("无法创建临时运行目录: {e}")))?;

    let id = generate_random_hex(12)?;
    let token = generate_random_hex(32)?;
    let pipe_name = format!(r"\\.\pipe\pc-control-elev-{id}");
    let token_file = run_dir.join(format!("{id}.tok"));

    fs::write(&token_file, &token)
        .map_err(|e| AppError::ElevationIpc(format!("无法写入一次性令牌文件: {e}")))?;

    let cleanup_token = || {
        let _ = fs::write(&token_file, "0".repeat(64));
        let _ = fs::remove_file(&token_file);
    };

    let exe_path = std::env::current_exe().map_err(|e| {
        cleanup_token();
        AppError::System(format!("无法获取当前可执行文件路径: {e}"))
    })?;

    let mut params = format!(
        "{WORKER_FLAG} --pipe \"{pipe_name}\" --parent-pid {} --token-file \"{}\" --ttl-secs {ttl_secs} --mode {}",
        std::process::id(),
        token_file.display(),
        mode.as_str()
    );
    if let Some(sid) = current_user_sid_string() {
        params.push_str(&format!(" --client-sid {sid}"));
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let verb_w = to_wide("runas");
    let file_w = to_wide(&exe_path.to_string_lossy());
    let params_w = to_wide(&params);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        nShow: SW_HIDE.0,
        ..unsafe { zeroed() }
    };

    if let Err(err) = unsafe { ShellExecuteExW(&mut info) } {
        cleanup_token();
        return Err(AppError::ElevationCancelled(err.message()));
    }

    let hproc = info.hProcess;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last_err = None;

    while Instant::now() < deadline {
        match send_request(&pipe_name, &token, WorkerPayload::Status) {
            Ok(resp) if resp.ok && resp.is_elevated => {
                cleanup_token();
                if !hproc.is_invalid() && !hproc.0.is_null() {
                    unsafe {
                        let _ = CloseHandle(hproc);
                    }
                }
                return Ok(ActiveSession {
                    pipe_name,
                    token,
                    worker_pid: resp.pid,
                    mode,
                    ttl_secs,
                    last_used: Instant::now(),
                    actions_executed: resp.actions_executed,
                });
            }
            Ok(resp) => {
                last_err = Some(resp.error.unwrap_or_else(|| "提权握手校验失败".into()));
                break;
            }
            Err(e) => {
                last_err = Some(e.to_string());
                if !hproc.is_invalid() && !hproc.0.is_null() {
                    let exited = unsafe { WaitForSingleObject(hproc, 0) == WAIT_OBJECT_0 };
                    if exited {
                        last_err = Some("提权 Worker 启动后提前退出".into());
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }

    cleanup_token();
    if !hproc.is_invalid() && !hproc.0.is_null() {
        unsafe {
            let _ = CloseHandle(hproc);
        }
    }
    Err(AppError::ElevationIpc(
        last_err.unwrap_or_else(|| "等待提权 Worker 就绪超时".into()),
    ))
}

#[cfg(windows)]
fn send_request(pipe_name: &str, token: &str, payload: WorkerPayload) -> AppResult<WorkerResponse> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Pipes::WaitNamedPipeW;

    let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = unsafe { WaitNamedPipeW(PCWSTR(pipe_w.as_ptr()), 1_000) };

    let handle = unsafe {
        CreateFileW(
            PCWSTR(pipe_w.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            HANDLE::default(),
        )
    }
    .map_err(|e| AppError::ElevationIpc(format!("无法连接提权命名管道: {e}")))?;

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _guard = HandleGuard(handle);

    let req = WorkerRequest {
        token: token.to_string(),
        payload,
    };
    let frame = encode_frame(&req)?;

    let mut written_total = 0;
    while written_total < frame.len() {
        let mut n = 0u32;
        unsafe { WriteFile(handle, Some(&frame[written_total..]), Some(&mut n), None) }
            .map_err(|e| AppError::ElevationIpc(format!("写入提权请求失败: {e}")))?;
        if n == 0 {
            return Err(AppError::ElevationIpc("写入提权请求返回 0 字节".into()));
        }
        written_total += n as usize;
    }
    unsafe {
        let _ = FlushFileBuffers(handle);
    }

    let mut len_buf = [0u8; 4];
    read_exact_sync(handle, &mut len_buf)?;
    let resp_len = validate_frame_len(u32::from_le_bytes(len_buf))?;
    let mut resp_buf = vec![0u8; resp_len];
    read_exact_sync(handle, &mut resp_buf)?;

    let resp: WorkerResponse = serde_json::from_slice(&resp_buf)
        .map_err(|e| AppError::ElevationIpc(format!("解析提权响应失败: {e}")))?;
    Ok(resp)
}

#[cfg(windows)]
fn read_exact_sync(handle: windows::Win32::Foundation::HANDLE, buf: &mut [u8]) -> AppResult<()> {
    use windows::Win32::Storage::FileSystem::ReadFile;

    let mut offset = 0;
    while offset < buf.len() {
        let mut n = 0u32;
        unsafe { ReadFile(handle, Some(&mut buf[offset..]), Some(&mut n), None) }
            .map_err(|e| AppError::ElevationIpc(format!("读取提权响应失败: {e}")))?;
        if n == 0 {
            return Err(AppError::ElevationIpc("提权通道意外关闭".into()));
        }
        offset += n as usize;
    }
    Ok(())
}

#[cfg(not(windows))]
fn spawn_worker(
    _run_dir: &PathBuf,
    _mode: ElevationMode,
    _ttl_secs: u64,
) -> AppResult<ActiveSession> {
    Err(AppError::System("仅支持 Windows 平台".into()))
}

#[cfg(not(windows))]
fn send_request(
    _pipe_name: &str,
    _token: &str,
    _payload: WorkerPayload,
) -> AppResult<WorkerResponse> {
    Err(AppError::System("仅支持 Windows 平台".into()))
}
