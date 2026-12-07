use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::startup_meta::enrich_startup_item;
use crate::core::types::{
    ActionPreview, ActionSpec, ElevatedCommand, RegHive, RiskLevel, StartupInventory, StartupItem,
    StartupSource,
};
use crate::core::win_util::{
    bytes_to_hex, encode_utf16_le_bom, extract_target_path, hex_to_bytes,
    is_startup_approved_enabled, make_startup_approved_bytes, run_hidden_oem, run_powershell_utf8,
    validate_safe_name, xml_escape,
};

pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_ONCE_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
pub const APPROVED_RUN: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
pub const APPROVED_RUN32: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32";
pub const APPROVED_FOLDER: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";
const UWP_APP_DATA: &str =
    r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

pub fn is_allowed_run_subkey(subkey: &str) -> bool {
    subkey.eq_ignore_ascii_case(RUN_SUBKEY) || subkey.eq_ignore_ascii_case(RUN_ONCE_SUBKEY)
}

pub fn is_allowed_approved_subkey(subkey: &str) -> bool {
    subkey.eq_ignore_ascii_case(APPROVED_RUN)
        || subkey.eq_ignore_ascii_case(APPROVED_RUN32)
        || subkey.eq_ignore_ascii_case(APPROVED_FOLDER)
}

pub fn user_startup_dir() -> Option<PathBuf> {
    std::env::var("APPDATA")
        .ok()
        .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}

pub fn common_startup_dir() -> Option<PathBuf> {
    std::env::var("ProgramData")
        .ok()
        .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}

pub fn validate_single_filename(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.eq_ignore_ascii_case("desktop.ini")
        || trimmed.contains(['\\', '/', ':'])
        || trimmed.chars().any(char::is_control)
    {
        return Err(AppError::InvalidInput(format!("非法启动目录文件名: {name}")));
    }
    Ok(trimmed.to_string())
}

pub fn validate_task_path(path: &str) -> AppResult<String> {
    let t = path.trim();
    if !t.starts_with('\\')
        || t.len() < 2
        || t.len() > 260
        || t.contains("..")
        || t.chars().any(char::is_control)
    {
        return Err(AppError::InvalidInput(format!("非法计划任务路径: {path}")));
    }
    Ok(t.to_string())
}

fn source_label(src: StartupSource) -> &'static str {
    match src {
        StartupSource::HkcuRun => "注册表 · 当前用户 Run",
        StartupSource::HkcuRunOnce => "注册表 · 当前用户 RunOnce",
        StartupSource::HklmRun => "注册表 · 所有用户 Run",
        StartupSource::HklmRunOnce => "注册表 · 所有用户 RunOnce",
        StartupSource::HklmRunWow64 => "注册表 · 32位 WOW64 Run",
        StartupSource::HklmRunOnceWow64 => "注册表 · 32位 WOW64 RunOnce",
        StartupSource::FolderUser => "启动文件夹 · 当前用户",
        StartupSource::FolderCommon => "启动文件夹 · 所有用户",
        StartupSource::ScheduledTask => "任务计划程序",
        StartupSource::UwpTask => "UWP / MSIX 应用",
    }
}

fn source_key(src: StartupSource) -> &'static str {
    match src {
        StartupSource::HkcuRun => "hkcu_run",
        StartupSource::HkcuRunOnce => "hkcu_run_once",
        StartupSource::HklmRun => "hklm_run",
        StartupSource::HklmRunOnce => "hklm_run_once",
        StartupSource::HklmRunWow64 => "hklm_run_wow64",
        StartupSource::HklmRunOnceWow64 => "hklm_run_once_wow64",
        StartupSource::FolderUser => "folder_user",
        StartupSource::FolderCommon => "folder_common",
        StartupSource::ScheduledTask => "scheduled_task",
        StartupSource::UwpTask => "uwp_task",
    }
}

fn parse_source(s: &str) -> AppResult<StartupSource> {
    match s {
        "hkcu_run" => Ok(StartupSource::HkcuRun),
        "hkcu_run_once" => Ok(StartupSource::HkcuRunOnce),
        "hklm_run" => Ok(StartupSource::HklmRun),
        "hklm_run_once" => Ok(StartupSource::HklmRunOnce),
        "hklm_run_wow64" => Ok(StartupSource::HklmRunWow64),
        "hklm_run_once_wow64" => Ok(StartupSource::HklmRunOnceWow64),
        "folder_user" => Ok(StartupSource::FolderUser),
        "folder_common" => Ok(StartupSource::FolderCommon),
        "scheduled_task" => Ok(StartupSource::ScheduledTask),
        "uwp_task" => Ok(StartupSource::UwpTask),
        _ => Err(AppError::InvalidInput(format!("未知启动项来源: {s}"))),
    }
}

fn registry_source_meta(src: StartupSource) -> Option<(RegHive, &'static str, bool, Option<&'static str>)> {
    match src {
        StartupSource::HkcuRun => Some((RegHive::Hkcu, RUN_SUBKEY, false, Some(APPROVED_RUN))),
        StartupSource::HkcuRunOnce => Some((RegHive::Hkcu, RUN_ONCE_SUBKEY, false, None)),
        StartupSource::HklmRun => Some((RegHive::Hklm, RUN_SUBKEY, false, Some(APPROVED_RUN))),
        StartupSource::HklmRunOnce => Some((RegHive::Hklm, RUN_ONCE_SUBKEY, false, None)),
        StartupSource::HklmRunWow64 => Some((RegHive::Hklm, RUN_SUBKEY, true, Some(APPROVED_RUN32))),
        StartupSource::HklmRunOnceWow64 => Some((RegHive::Hklm, RUN_ONCE_SUBKEY, true, None)),
        _ => None,
    }
}

/// Scans all 7 Windows startup locations and merges Task Manager `StartupApproved` states.
pub fn list_startup_items(include_system_tasks: bool) -> AppResult<StartupInventory> {
    // Launch Task Scheduler scan concurrently while registry/folder/UWP lookups execute locally.
    let task_handle =
        std::thread::spawn(move || scan_startup_scheduled_tasks(include_system_tasks));
    let mut items = Vec::new();

    #[cfg(windows)]
    {
        use crate::core::win_util::reg;

        // 1-3. Registry Run & RunOnce (HKCU, HKLM, HKLM WOW6432Node)
        let reg_sources = [
            (StartupSource::HkcuRun, "HKCU\\...\\Run"),
            (StartupSource::HkcuRunOnce, "HKCU\\...\\RunOnce"),
            (StartupSource::HklmRun, "HKLM\\...\\Run"),
            (StartupSource::HklmRunOnce, "HKLM\\...\\RunOnce"),
            (StartupSource::HklmRunWow64, "HKLM\\WOW6432Node\\...\\Run"),
            (StartupSource::HklmRunOnceWow64, "HKLM\\WOW6432Node\\...\\RunOnce"),
        ];

        for (src, loc_label) in reg_sources {
            let Some((hive, subkey, wow64, approved_key)) = registry_source_meta(src) else {
                continue;
            };
            let values = reg::enum_string_values(hive, subkey, wow64);
            for entry in values {
                let enabled = match approved_key {
                    Some(ak) => reg::read_binary(hive, ak, &entry.name, false)
                        .map(|b| is_startup_approved_enabled(&b))
                        .unwrap_or(true),
                    None => true,
                };
                let (target_path, target_exists) = extract_target_path(&entry.value);
                let meta = enrich_startup_item(
                    &entry.name,
                    loc_label,
                    &entry.value,
                    target_path.as_deref(),
                    target_exists,
                    false,
                    None,
                );
                items.push(StartupItem {
                    id: format!("{}:{}", source_key(src), entry.name),
                    name: entry.name.clone(),
                    display_name: meta.display_name,
                    friendly_desc: meta.friendly_desc,
                    category: meta.category,
                    advice: meta.advice,
                    advice_label: meta.advice_label,
                    source: src,
                    source_label: source_label(src).to_string(),
                    command: entry.value,
                    target_path,
                    target_exists,
                    enabled,
                    requires_elevation: hive == RegHive::Hklm,
                    location: loc_label.to_string(),
                    publisher_or_author: meta.publisher,
                    trigger_info: Some(if approved_key.is_some() {
                        "登录时".into()
                    } else {
                        "下次登录执行一次".into()
                    }),
                    delay: None,
                    run_elevated: false,
                    is_system_task: false,
                    can_toggle: approved_key.is_some(),
                    can_delete: true,
                    raw_key: subkey.to_string(),
                    raw_name: entry.name,
                });
            }
        }

        // 4. Startup Folders (User & All Users)
        let folder_defs = [
            (StartupSource::FolderUser, user_startup_dir(), RegHive::Hkcu, "shell:startup"),
            (StartupSource::FolderCommon, common_startup_dir(), RegHive::Hklm, "shell:common startup"),
        ];
        for (src, dir_opt, hive, loc_label) in folder_defs {
            let Some(dir) = dir_opt else { continue };
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for ent in rd.flatten() {
                let path = ent.path();
                if !path.is_file() {
                    continue;
                }
                let fname = ent.file_name().to_string_lossy().into_owned();
                if fname.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let enabled = reg::read_binary(hive, APPROVED_FOLDER, &fname, false)
                    .map(|b| is_startup_approved_enabled(&b))
                    .unwrap_or(true);
                let display = Path::new(&fname)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| fname.clone());
                let full_str = path.to_string_lossy().into_owned();
                let exists = path.exists();
                let meta = enrich_startup_item(
                    &display,
                    loc_label,
                    &full_str,
                    Some(&full_str),
                    exists,
                    false,
                    None,
                );
                items.push(StartupItem {
                    id: format!("{}:{fname}", source_key(src)),
                    name: display,
                    display_name: meta.display_name,
                    friendly_desc: meta.friendly_desc,
                    category: meta.category,
                    advice: meta.advice,
                    advice_label: meta.advice_label,
                    source: src,
                    source_label: source_label(src).to_string(),
                    command: full_str.clone(),
                    target_path: Some(full_str),
                    target_exists: exists,
                    enabled,
                    requires_elevation: src == StartupSource::FolderCommon,
                    location: loc_label.to_string(),
                    publisher_or_author: meta.publisher,
                    trigger_info: Some("登录时".into()),
                    delay: None,
                    run_elevated: false,
                    is_system_task: false,
                    can_toggle: true,
                    can_delete: true,
                    raw_key: dir.to_string_lossy().into_owned(),
                    raw_name: fname,
                });
            }
        }

        // 7. UWP / MSIX StartupTask entries
        for pkg in reg::enum_subkeys(RegHive::Hkcu, UWP_APP_DATA, false) {
            let st_root = format!(r"{UWP_APP_DATA}\{pkg}\StartupTask");
            for task_id in reg::enum_subkeys(RegHive::Hkcu, &st_root, false) {
                let full_key = format!(r"{st_root}\{task_id}");
                let state = reg::read_dword(RegHive::Hkcu, &full_key, "State", false).unwrap_or(0);
                // 0 = Disabled, 1 = DisabledByUser, 2 = Enabled, 3 = DisabledByPolicy, 4 = EnabledByPolicy
                let enabled = state == 2 || state == 4;
                let locked_by_policy = state == 3 || state == 4;
                let short_pkg = pkg.split('_').next().unwrap_or(&pkg).to_string();
                let display_name = if task_id.eq_ignore_ascii_case("StartupTask") {
                    short_pkg.clone()
                } else {
                    format!("{short_pkg} ({task_id})")
                };
                let loc_str = format!("UWP\\{short_pkg}");
                let meta = enrich_startup_item(
                    &display_name,
                    &loc_str,
                    &pkg,
                    None,
                    true,
                    false,
                    None,
                );
                items.push(StartupItem {
                    id: format!("uwp_task:{pkg}\\{task_id}"),
                    name: display_name,
                    display_name: meta.display_name,
                    friendly_desc: meta.friendly_desc,
                    category: meta.category,
                    advice: meta.advice,
                    advice_label: meta.advice_label,
                    source: StartupSource::UwpTask,
                    source_label: source_label(StartupSource::UwpTask).to_string(),
                    command: pkg.clone(),
                    target_path: None,
                    target_exists: true,
                    enabled,
                    requires_elevation: false,
                    location: loc_str,
                    publisher_or_author: meta.publisher,
                    trigger_info: Some(if locked_by_policy {
                        "登录时（受策略锁定）".into()
                    } else {
                        "登录时 (MSIX)".into()
                    }),
                    delay: None,
                    run_elevated: false,
                    is_system_task: false,
                    can_toggle: !locked_by_policy,
                    can_delete: false,
                    raw_key: full_key,
                    raw_name: task_id,
                });
            }
        }
    }

    // 6. Task Scheduler Logon / Boot tasks (joined from concurrent thread)
    let (task_items, hidden_sys) = task_handle.join().unwrap_or_else(|_| (Vec::new(), 0));
    items.extend(task_items);

    // Sort: user/3rd-party first, enabled first, then by name
    items.sort_by(|a, b| {
        a.is_system_task
            .cmp(&b.is_system_task)
            .then_with(|| source_key(a.source).cmp(source_key(b.source)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let mut by_source: HashMap<String, usize> = HashMap::new();
    let mut enabled_count = 0usize;
    let mut broken_count = 0usize;
    for item in &items {
        *by_source
            .entry(source_key(item.source).to_string())
            .or_insert(0) += 1;
        if item.enabled {
            enabled_count += 1;
        }
        if !item.target_exists {
            broken_count += 1;
        }
    }
    let total_count = items.len();
    let disabled_count = total_count.saturating_sub(enabled_count);

    Ok(StartupInventory {
        items,
        total_count,
        enabled_count,
        disabled_count,
        broken_count,
        hidden_system_tasks_count: hidden_sys,
        by_source,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PsStartupTask {
    task_name: String,
    task_path: String,
    enabled: bool,
    author: Option<String>,
    run_level: Option<String>,
    trigger_types: Option<String>,
    delay: Option<String>,
    execute: Option<String>,
    arguments: Option<String>,
}

fn scan_startup_scheduled_tasks(include_system: bool) -> (Vec<StartupItem>, usize) {
    let script = r#"
$res = @(Get-ScheduledTask -ErrorAction SilentlyContinue | ForEach-Object {
  $trigs = @($_.Triggers | Where-Object { $_.CimClass.CimClassName -in @('MSFT_TaskLogonTrigger','MSFT_TaskBootTrigger') })
  if ($trigs.Count -eq 0) { return }
  $act = $_.Actions | Where-Object { $_.CimClass.CimClassName -eq 'MSFT_TaskExecAction' } | Select-Object -First 1
  $tNames = ($trigs | ForEach-Object { if ($_.CimClass.CimClassName -eq 'MSFT_TaskBootTrigger') { '开机时' } else { '登录时' } } | Select-Object -Unique) -join ' / '
  $delay = ($trigs | Where-Object { $_.Delay } | Select-Object -First 1 -ExpandProperty Delay)
  [PSCustomObject]@{
    taskName = $_.TaskName
    taskPath = $_.TaskPath
    enabled = [bool]$_.Settings.Enabled
    author = $_.Author
    runLevel = [string]$_.Principal.RunLevel
    triggerTypes = $tNames
    delay = if ($delay) { [string]$delay } else { $null }
    execute = if ($act) { [string]$act.Execute } else { '' }
    arguments = if ($act -and $act.Arguments) { [string]$act.Arguments } else { '' }
  }
})
if ($res.Count -eq 0) { '[]' } else { ConvertTo-Json -InputObject $res -Depth 3 -Compress }
"#;

    let Ok(out) = run_powershell_utf8(script) else {
        return (Vec::new(), 0);
    };
    if out.code != 0 {
        return (Vec::new(), 0);
    }
    let trimmed = out.stdout.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return (Vec::new(), 0);
    }
    let parsed: Vec<PsStartupTask> = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => match serde_json::from_str::<PsStartupTask>(trimmed) {
            Ok(one) => vec![one],
            Err(_) => return (Vec::new(), 0),
        },
    };

    let mut hidden = 0usize;
    let mut items = Vec::new();
    for t in parsed {
        let is_sys = t.task_path.starts_with(r"\Microsoft\Windows\")
            || t.task_path.starts_with(r"\Microsoft\Office\");
        if is_sys && !include_system {
            hidden += 1;
            continue;
        }
        let full_path = if t.task_path.ends_with('\\') {
            format!("{}{}", t.task_path, t.task_name)
        } else {
            format!("{}\\{}", t.task_path, t.task_name)
        };
        let exec = t.execute.unwrap_or_default();
        let args = t.arguments.unwrap_or_default();
        let command = if args.is_empty() {
            exec.clone()
        } else if exec.is_empty() {
            "(COM/内置处理器)".into()
        } else {
            format!("{exec} {args}")
        };
        let (target_path, target_exists) = if exec.trim().is_empty() {
            (None, true)
        } else {
            extract_target_path(&exec)
        };
        let run_elevated = t
            .run_level
            .as_deref()
            .map(|r| r.eq_ignore_ascii_case("Highest"))
            .unwrap_or(false);
        let author = t
            .author
            .filter(|a| !a.trim().is_empty() && !a.starts_with("$(@"));

        let meta = enrich_startup_item(
            &t.task_name,
            &t.task_path,
            &command,
            target_path.as_deref(),
            target_exists,
            is_sys,
            author.as_deref(),
        );

        items.push(StartupItem {
            id: format!("scheduled_task:{full_path}"),
            name: t.task_name.clone(),
            display_name: meta.display_name,
            friendly_desc: meta.friendly_desc,
            category: meta.category,
            advice: meta.advice,
            advice_label: meta.advice_label,
            source: StartupSource::ScheduledTask,
            source_label: source_label(StartupSource::ScheduledTask).to_string(),
            command,
            target_path,
            target_exists,
            enabled: t.enabled,
            requires_elevation: true,
            location: t.task_path,
            publisher_or_author: meta.publisher,
            trigger_info: t.trigger_types,
            delay: t.delay,
            run_elevated,
            is_system_task: is_sys,
            can_toggle: true,
            can_delete: !is_sys,
            raw_key: full_path,
            raw_name: t.task_name,
        });
    }

    (items, hidden)
}

/// Executes a whitelisted `schtasks.exe` operation (called directly or inside `--elevated-worker`).
pub fn execute_schtasks_op(
    op: &str,
    task_path: &str,
    xml_content: Option<&str>,
) -> AppResult<Value> {
    let tn = validate_task_path(task_path)?;
    match op {
        "enable" => {
            let out = run_hidden_oem("schtasks.exe", &["/Change", "/TN", &tn, "/ENABLE"])?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "启用计划任务失败: {}",
                    first_err(&out.stderr, &out.stdout)
                )));
            }
            Ok(json!({ "taskPath": tn, "enabled": true }))
        }
        "disable" => {
            let out = run_hidden_oem("schtasks.exe", &["/Change", "/TN", &tn, "/DISABLE"])?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "禁用计划任务失败: {}",
                    first_err(&out.stderr, &out.stdout)
                )));
            }
            Ok(json!({ "taskPath": tn, "enabled": false }))
        }
        "delete" => {
            let out = run_hidden_oem("schtasks.exe", &["/Delete", "/TN", &tn, "/F"])?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "删除计划任务失败: {}",
                    first_err(&out.stderr, &out.stdout)
                )));
            }
            Ok(json!({ "taskPath": tn, "deleted": true }))
        }
        "run" => {
            let out = run_hidden_oem("schtasks.exe", &["/Run", "/TN", &tn])?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "立即运行计划任务失败: {}",
                    first_err(&out.stderr, &out.stdout)
                )));
            }
            Ok(json!({ "taskPath": tn, "triggered": true }))
        }
        "export_xml" => {
            let out = run_hidden_oem("schtasks.exe", &["/Query", "/TN", &tn, "/XML"])?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "导出计划任务 XML 失败: {}",
                    first_err(&out.stderr, &out.stdout)
                )));
            }
            Ok(json!({ "taskPath": tn, "xml": out.stdout }))
        }
        "register_xml" => {
            let xml = xml_content
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::InvalidInput("缺少计划任务 XML 内容".into()))?;
            let tmp = std::env::temp_dir()
                .join(format!("pc-control-task-{}.xml", uuid::Uuid::new_v4()));
            fs::write(&tmp, encode_utf16_le_bom(xml))
                .map_err(|e| AppError::System(format!("写入临时 XML 失败: {e}")))?;
            let tmp_str = tmp.to_string_lossy().into_owned();
            let res = run_hidden_oem("schtasks.exe", &["/Create", "/TN", &tn, "/XML", &tmp_str, "/F"]);
            let _ = fs::remove_file(&tmp);
            let out = res?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "注册计划任务失败: {}",
                    first_err(&out.stderr, &out.stdout)
                )));
            }
            Ok(json!({ "taskPath": tn, "registered": true }))
        }
        _ => Err(AppError::InvalidInput(format!("不支持的计划任务操作: {op}"))),
    }
}

fn first_err(stderr: &str, stdout: &str) -> String {
    let s = stderr.trim();
    if !s.is_empty() {
        s.to_string()
    } else {
        stdout.trim().to_string()
    }
}

/// Builds a clean Task Scheduler 1.2 XML for a custom logon startup task (with optional delay & admin).
pub fn build_logon_startup_task_xml(
    description: &str,
    exe_path: &str,
    arguments: &str,
    working_dir: &str,
    delay_secs: u32,
    run_elevated: bool,
) -> String {
    let delay_xml = if delay_secs > 0 {
        format!("\n      <Delay>PT{delay_secs}S</Delay>")
    } else {
        String::new()
    };
    let args_xml = if arguments.trim().is_empty() {
        String::new()
    } else {
        format!("\n      <Arguments>{}</Arguments>", xml_escape(arguments.trim()))
    };
    let wd_xml = if working_dir.trim().is_empty() {
        String::new()
    } else {
        format!(
            "\n      <WorkingDirectory>{}</WorkingDirectory>",
            xml_escape(working_dir.trim())
        )
    };
    let run_level = if run_elevated {
        "HighestAvailable"
    } else {
        "LeastPrivilege"
    };
    let user_id = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(dom), Ok(u)) if !dom.is_empty() => format!("{dom}\\{u}"),
        (_, Ok(u)) => u,
        _ => String::new(),
    };
    let user_xml = if user_id.is_empty() {
        String::new()
    } else {
        format!("\n      <UserId>{}</UserId>", xml_escape(&user_id))
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>PC Control</Author>
    <Description>{desc}</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>{delay_xml}
      <Enabled>true</Enabled>{user_xml}
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>{run_level}</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>{args_xml}{wd_xml}
    </Exec>
  </Actions>
</Task>"#,
        desc = xml_escape(description),
        cmd = xml_escape(exe_path.trim()),
    )
}

// ---------------------------------------------------------------------------
// ActionEngine Handlers for Module A (Startup)
// ---------------------------------------------------------------------------

pub struct StartupToggleAction;

impl StartupToggleAction {
    fn parse_input(input: &Value) -> AppResult<(StartupSource, String, String, bool)> {
        let src = parse_source(
            input
                .get("source")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少 source".into()))?,
        )?;
        let raw_key = input
            .get("rawKey")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let raw_name = input
            .get("rawName")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少 rawName".into()))?
            .to_string();
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled 布尔值".into()))?;
        Ok((src, raw_key, raw_name, enabled))
    }

    #[cfg(windows)]
    fn read_item_snapshot(src: StartupSource, raw_key: &str, raw_name: &str) -> AppResult<(bool, Value)> {
        use crate::core::win_util::reg;
        match src {
            StartupSource::HkcuRun | StartupSource::HklmRun | StartupSource::HklmRunWow64 => {
                let (hive, _, _, approved) = registry_source_meta(src).unwrap();
                let ak = approved.unwrap();
                let prev = reg::read_binary(hive, ak, raw_name, false);
                let cur_enabled = prev
                    .as_deref()
                    .map(is_startup_approved_enabled)
                    .unwrap_or(true);
                Ok((
                    cur_enabled,
                    json!({
                        "source": source_key(src),
                        "rawKey": ak,
                        "rawName": raw_name,
                        "enabled": cur_enabled,
                        "prevBytesHex": prev.as_deref().map(bytes_to_hex),
                    }),
                ))
            }
            StartupSource::FolderUser | StartupSource::FolderCommon => {
                let hive = if src == StartupSource::FolderUser {
                    RegHive::Hkcu
                } else {
                    RegHive::Hklm
                };
                let fname = validate_single_filename(raw_name)?;
                let prev = reg::read_binary(hive, APPROVED_FOLDER, &fname, false);
                let cur_enabled = prev
                    .as_deref()
                    .map(is_startup_approved_enabled)
                    .unwrap_or(true);
                Ok((
                    cur_enabled,
                    json!({
                        "source": source_key(src),
                        "rawKey": APPROVED_FOLDER,
                        "rawName": fname,
                        "enabled": cur_enabled,
                        "prevBytesHex": prev.as_deref().map(bytes_to_hex),
                    }),
                ))
            }
            StartupSource::UwpTask => {
                if !raw_key.starts_with(UWP_APP_DATA) {
                    return Err(AppError::InvalidInput("非法 UWP StartupTask 注册表路径".into()));
                }
                let state = reg::read_dword(RegHive::Hkcu, raw_key, "State", false).unwrap_or(0);
                if state == 3 || state == 4 {
                    return Err(AppError::InvalidInput("该 UWP 启动项受系统策略锁定，无法修改".into()));
                }
                let cur_enabled = state == 2;
                Ok((
                    cur_enabled,
                    json!({
                        "source": "uwp_task",
                        "rawKey": raw_key,
                        "rawName": raw_name,
                        "enabled": cur_enabled,
                        "prevState": state,
                    }),
                ))
            }
            StartupSource::ScheduledTask => {
                let tn = validate_task_path(raw_key)?;
                let out = run_hidden_oem("schtasks.exe", &["/Query", "/TN", &tn, "/XML"])?;
                let cur_enabled = if out.code == 0 {
                    !out.stdout.contains("<Enabled>false</Enabled>")
                } else {
                    true
                };
                Ok((
                    cur_enabled,
                    json!({
                        "source": "scheduled_task",
                        "rawKey": tn,
                        "rawName": raw_name,
                        "enabled": cur_enabled,
                    }),
                ))
            }
            _ => Err(AppError::InvalidInput("RunOnce 启动项不支持软禁用，可直接删除（支持快照回滚）".into())),
        }
    }
}

impl ActionHandler for StartupToggleAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "startup.item.toggle".into(),
            module: "startup".into(),
            title: "启用 / 禁用开机自启动项".into(),
            description: "同步 Windows 任务管理器 StartupApproved / 计划任务状态，保留原始命令并支持一键回滚".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let (src, raw_key, raw_name, target_enabled) = Self::parse_input(input)?;
        #[cfg(windows)]
        let (cur_enabled, before) = Self::read_item_snapshot(src, &raw_key, &raw_name)?;
        #[cfg(not(windows))]
        let (cur_enabled, before) = (false, json!({}));

        let needs_elev = matches!(
            src,
            StartupSource::HklmRun
                | StartupSource::HklmRunWow64
                | StartupSource::FolderCommon
                | StartupSource::ScheduledTask
        );
        let verb = if target_enabled { "启用" } else { "禁用" };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: format!("{verb}自启动：{raw_name}"),
            summary: format!("{verb}「{raw_name}」({})", source_label(src)),
            requires_elevation: needs_elev,
            risk: if needs_elev {
                RiskLevel::Elevated
            } else {
                RiskLevel::Safe
            },
            before,
            after: json!({
                "source": source_key(src),
                "rawKey": raw_key,
                "rawName": raw_name,
                "enabled": target_enabled,
            }),
            changed: cur_enabled != target_enabled,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let (src, raw_key, raw_name, target_enabled) = Self::parse_input(input)?;
        let verb = if target_enabled { "已启用" } else { "已禁用" };

        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            match src {
                StartupSource::HkcuRun => {
                    let bytes = make_startup_approved_bytes(target_enabled);
                    reg::write_binary(RegHive::Hkcu, APPROVED_RUN, &raw_name, &bytes, false)?;
                    Ok((
                        format!("{verb}「{raw_name}」(HKCU Run)"),
                        json!({ "source": "hkcu_run", "rawName": raw_name, "enabled": target_enabled }),
                        false,
                    ))
                }
                StartupSource::FolderUser => {
                    let fname = validate_single_filename(&raw_name)?;
                    let bytes = make_startup_approved_bytes(target_enabled);
                    reg::write_binary(RegHive::Hkcu, APPROVED_FOLDER, &fname, &bytes, false)?;
                    Ok((
                        format!("{verb}「{fname}」(用户启动目录)"),
                        json!({ "source": "folder_user", "rawName": fname, "enabled": target_enabled }),
                        false,
                    ))
                }
                StartupSource::HklmRun | StartupSource::HklmRunWow64 | StartupSource::FolderCommon => {
                    let subkey = match src {
                        StartupSource::HklmRun => APPROVED_RUN,
                        StartupSource::HklmRunWow64 => APPROVED_RUN32,
                        _ => APPROVED_FOLDER,
                    };
                    let bytes = make_startup_approved_bytes(target_enabled);
                    ctx.elevated.execute(ElevatedCommand::SetHklmStartupApproved {
                        subkey: subkey.into(),
                        value_name: raw_name.clone(),
                        bytes_hex: Some(bytes_to_hex(&bytes)),
                    })?;
                    Ok((
                        format!("{verb}「{raw_name}」({})", source_label(src)),
                        json!({ "source": source_key(src), "rawName": raw_name, "enabled": target_enabled }),
                        true,
                    ))
                }
                StartupSource::UwpTask => {
                    if !raw_key.starts_with(UWP_APP_DATA) {
                        return Err(AppError::InvalidInput("非法 UWP 键路径".into()));
                    }
                    let new_state = if target_enabled { 2u32 } else { 1u32 };
                    reg::write_dword(RegHive::Hkcu, &raw_key, "State", new_state, false)?;
                    Ok((
                        format!("{verb}「{raw_name}」(UWP)"),
                        json!({ "source": "uwp_task", "rawKey": raw_key, "enabled": target_enabled, "state": new_state }),
                        false,
                    ))
                }
                StartupSource::ScheduledTask => {
                    let tn = validate_task_path(&raw_key)?;
                    let op = if target_enabled { "enable" } else { "disable" };
                    ctx.elevated.execute(ElevatedCommand::ScheduledTaskOp {
                        op: op.into(),
                        task_path: tn.clone(),
                        xml_content: None,
                    })?;
                    Ok((
                        format!("{verb}计划任务「{raw_name}」"),
                        json!({ "source": "scheduled_task", "rawKey": tn, "enabled": target_enabled }),
                        true,
                    ))
                }
                _ => Err(AppError::InvalidInput("不支持软禁用该来源".into())),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, verb, src, raw_key, raw_name, target_enabled);
            Err(AppError::System("仅支持 Windows".into()))
        }
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let src = parse_source(
            snapshot
                .get("source")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 source".into()))?,
        )?;
        let raw_key = snapshot
            .get("rawKey")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let raw_name = snapshot
            .get("rawName")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 rawName".into()))?;
        let prev_enabled = snapshot
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            match src {
                StartupSource::HkcuRun | StartupSource::FolderUser => {
                    let ak = if src == StartupSource::HkcuRun {
                        APPROVED_RUN
                    } else {
                        APPROVED_FOLDER
                    };
                    if let Some(hex) = snapshot.get("prevBytesHex").and_then(Value::as_str) {
                        let bytes = hex_to_bytes(hex)?;
                        reg::write_binary(RegHive::Hkcu, ak, raw_name, &bytes, false)?;
                    } else {
                        reg::delete_value(RegHive::Hkcu, ak, raw_name, false)?;
                    }
                    Ok((
                        format!("已恢复「{raw_name}」的原始启用状态"),
                        json!({ "rawName": raw_name, "enabled": prev_enabled }),
                        false,
                    ))
                }
                StartupSource::HklmRun | StartupSource::HklmRunWow64 | StartupSource::FolderCommon => {
                    let ak = match src {
                        StartupSource::HklmRun => APPROVED_RUN,
                        StartupSource::HklmRunWow64 => APPROVED_RUN32,
                        _ => APPROVED_FOLDER,
                    };
                    let bytes_hex = snapshot
                        .get("prevBytesHex")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    ctx.elevated.execute(ElevatedCommand::SetHklmStartupApproved {
                        subkey: ak.into(),
                        value_name: raw_name.into(),
                        bytes_hex,
                    })?;
                    Ok((
                        format!("已恢复「{raw_name}」的原始启用状态"),
                        json!({ "rawName": raw_name, "enabled": prev_enabled }),
                        true,
                    ))
                }
                StartupSource::UwpTask => {
                    let prev_state = snapshot
                        .get("prevState")
                        .and_then(Value::as_u64)
                        .unwrap_or(if prev_enabled { 2 } else { 1 })
                        as u32;
                    reg::write_dword(RegHive::Hkcu, raw_key, "State", prev_state, false)?;
                    Ok((
                        format!("已恢复 UWP「{raw_name}」原始状态 ({prev_state})"),
                        json!({ "rawName": raw_name, "state": prev_state }),
                        false,
                    ))
                }
                StartupSource::ScheduledTask => {
                    let op = if prev_enabled { "enable" } else { "disable" };
                    ctx.elevated.execute(ElevatedCommand::ScheduledTaskOp {
                        op: op.into(),
                        task_path: raw_key.into(),
                        xml_content: None,
                    })?;
                    Ok((
                        format!("已恢复计划任务「{raw_name}」状态"),
                        json!({ "rawName": raw_name, "enabled": prev_enabled }),
                        true,
                    ))
                }
                _ => Err(AppError::RollbackUnavailable("不支持回滚该来源".into())),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, src, raw_key, raw_name, prev_enabled);
            Err(AppError::System("仅支持 Windows".into()))
        }
    }
}

pub struct StartupAddAction;

impl StartupAddAction {
    fn parse(input: &Value) -> AppResult<(String, String, String, String, String, u32, bool)> {
        let target = input
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("hkcu_run")
            .to_string();
        if !matches!(target.as_str(), "hkcu_run" | "hklm_run" | "scheduled_task") {
            return Err(AppError::InvalidInput(format!("不支持的添加目标: {target}")));
        }
        let name = validate_safe_name(
            input
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("请输入启动项名称".into()))?,
            80,
        )?;
        let exe_path = input
            .get("exePath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("请输入程序路径".into()))?
            .to_string();
        let arguments = input
            .get("arguments")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let working_dir = input
            .get("workingDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let delay_secs = input
            .get("delaySecs")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(3600) as u32;
        let run_elevated = input
            .get("runElevated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok((
            target,
            name,
            exe_path,
            arguments,
            working_dir,
            delay_secs,
            run_elevated,
        ))
    }

    fn format_reg_command(exe_path: &str, arguments: &str) -> String {
        let quoted = if exe_path.starts_with('"') {
            exe_path.to_string()
        } else if exe_path.contains(' ') {
            format!("\"{exe_path}\"")
        } else {
            exe_path.to_string()
        };
        if arguments.is_empty() {
            quoted
        } else {
            format!("{quoted} {arguments}")
        }
    }
}

impl ActionHandler for StartupAddAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "startup.item.add".into(),
            module: "startup".into(),
            title: "新增自定义开机自启动项".into(),
            description: "支持写入 HKCU/HKLM Run 注册表，或创建支持延迟启动与管理员静默自启的计划任务".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let (target, name, exe_path, arguments, working_dir, delay_secs, run_elevated) =
            Self::parse(input)?;
        let effective_target = if delay_secs > 0 || run_elevated {
            "scheduled_task"
        } else {
            target.as_str()
        };
        let needs_elev = effective_target != "hkcu_run";
        let task_path = format!(r"\PCControl\Startup\{name}");
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: format!("新增自启动：{name}"),
            summary: format!("新增「{name}」至 {effective_target}"),
            requires_elevation: needs_elev,
            risk: if needs_elev {
                RiskLevel::Elevated
            } else {
                RiskLevel::Safe
            },
            before: json!({
                "existed": false,
                "target": effective_target,
                "name": name,
                "taskPath": task_path,
            }),
            after: json!({
                "target": effective_target,
                "name": name,
                "exePath": exe_path,
                "arguments": arguments,
                "workingDir": working_dir,
                "delaySecs": delay_secs,
                "runElevated": run_elevated,
            }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let (target, name, exe_path, arguments, working_dir, delay_secs, run_elevated) =
            Self::parse(input)?;
        let effective_target = if delay_secs > 0 || run_elevated {
            "scheduled_task"
        } else {
            target.as_str()
        };

        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            match effective_target {
                "hkcu_run" => {
                    let cmd = Self::format_reg_command(&exe_path, &arguments);
                    reg::write_string(RegHive::Hkcu, RUN_SUBKEY, &name, &cmd, false, false)?;
                    let _ = reg::delete_value(RegHive::Hkcu, APPROVED_RUN, &name, false);
                    Ok((
                        format!("已添加「{name}」到当前用户自启动 (HKCU Run)"),
                        json!({ "target": "hkcu_run", "name": name, "command": cmd }),
                        false,
                    ))
                }
                "hklm_run" => {
                    let cmd = Self::format_reg_command(&exe_path, &arguments);
                    ctx.elevated.execute(ElevatedCommand::SetHklmRunValue {
                        subkey: RUN_SUBKEY.into(),
                        wow64_32: false,
                        value_name: name.clone(),
                        value: Some(cmd.clone()),
                        is_expand_sz: false,
                    })?;
                    Ok((
                        format!("已添加「{name}」到所有用户自启动 (HKLM Run)"),
                        json!({ "target": "hklm_run", "name": name, "command": cmd }),
                        true,
                    ))
                }
                _ => {
                    let task_path = format!(r"\PCControl\Startup\{name}");
                    let xml = build_logon_startup_task_xml(
                        &format!("PC Control 托管自启动项：{name}"),
                        &exe_path,
                        &arguments,
                        &working_dir,
                        delay_secs,
                        run_elevated,
                    );
                    ctx.elevated.execute(ElevatedCommand::ScheduledTaskOp {
                        op: "register_xml".into(),
                        task_path: task_path.clone(),
                        xml_content: Some(xml),
                    })?;
                    let extra = match (delay_secs > 0, run_elevated) {
                        (true, true) => format!("延迟 {delay_secs}s · 管理员"),
                        (true, false) => format!("延迟 {delay_secs}s"),
                        (false, true) => "管理员静默自启".into(),
                        _ => "登录触发".into(),
                    };
                    Ok((
                        format!("已创建计划任务自启动「{name}」({extra})"),
                        json!({ "target": "scheduled_task", "taskPath": task_path, "delaySecs": delay_secs, "runElevated": run_elevated }),
                        true,
                    ))
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, effective_target, name, exe_path, arguments, working_dir, delay_secs, run_elevated);
            Err(AppError::System("仅支持 Windows".into()))
        }
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let target = snapshot
            .get("target")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 target".into()))?;
        let name = snapshot
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 name".into()))?;

        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            match target {
                "hkcu_run" => {
                    reg::delete_value(RegHive::Hkcu, RUN_SUBKEY, name, false)?;
                    Ok((
                        format!("已撤销新增的自启动项「{name}」"),
                        json!({ "removed": name }),
                        false,
                    ))
                }
                "hklm_run" => {
                    ctx.elevated.execute(ElevatedCommand::SetHklmRunValue {
                        subkey: RUN_SUBKEY.into(),
                        wow64_32: false,
                        value_name: name.into(),
                        value: None,
                        is_expand_sz: false,
                    })?;
                    Ok((
                        format!("已撤销新增的系统自启动项「{name}」"),
                        json!({ "removed": name }),
                        true,
                    ))
                }
                "scheduled_task" => {
                    let tp = snapshot
                        .get("taskPath")
                        .and_then(Value::as_str)
                        .ok_or_else(|| AppError::RollbackUnavailable("缺少 taskPath".into()))?;
                    ctx.elevated.execute(ElevatedCommand::ScheduledTaskOp {
                        op: "delete".into(),
                        task_path: tp.into(),
                        xml_content: None,
                    })?;
                    Ok((
                        format!("已删除新增的计划任务自启动「{name}」"),
                        json!({ "removed": tp }),
                        true,
                    ))
                }
                _ => Err(AppError::RollbackUnavailable("未知目标".into())),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, target, name);
            Err(AppError::System("仅支持 Windows".into()))
        }
    }
}

pub struct StartupRemoveAction;

impl StartupRemoveAction {
    fn parse(input: &Value) -> AppResult<(StartupSource, String, String)> {
        let src = parse_source(
            input
                .get("source")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少 source".into()))?,
        )?;
        let raw_key = input
            .get("rawKey")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let raw_name = input
            .get("rawName")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少 rawName".into()))?
            .to_string();
        Ok((src, raw_key, raw_name))
    }
}

impl ActionHandler for StartupRemoveAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "startup.item.remove".into(),
            module: "startup".into(),
            title: "删除开机自启动项（自动备份快照）".into(),
            description: "删除前完整备份注册表值/快捷方式字节/任务 XML，支持在审计页一键还原".into(),
            risk: RiskLevel::High,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let (src, raw_key, raw_name) = Self::parse(input)?;
        #[cfg(windows)]
        let before = {
            use crate::core::win_util::reg;
            if let Some((hive, subkey, wow64, approved)) = registry_source_meta(src) {
                let (val, is_expand) = reg::read_string(hive, subkey, &raw_name, wow64)
                    .ok_or_else(|| AppError::NotFound(format!("启动项不存在: {raw_name}")))?;
                let approved_hex = approved
                    .and_then(|ak| reg::read_binary(hive, ak, &raw_name, false))
                    .map(|b| bytes_to_hex(&b));
                json!({
                    "source": source_key(src),
                    "subkey": subkey,
                    "wow64": wow64,
                    "rawName": raw_name,
                    "value": val,
                    "isExpandSz": is_expand,
                    "approvedSubkey": approved,
                    "approvedHex": approved_hex,
                })
            } else if matches!(src, StartupSource::FolderUser | StartupSource::FolderCommon) {
                let fname = validate_single_filename(&raw_name)?;
                let dir = if src == StartupSource::FolderUser {
                    user_startup_dir()
                } else {
                    common_startup_dir()
                }
                .ok_or_else(|| AppError::System("无法定位启动目录".into()))?;
                let full = dir.join(&fname);
                let data = fs::read(&full)
                    .map_err(|e| AppError::NotFound(format!("无法读取启动文件 {fname}: {e}")))?;
                if data.len() > 2 * 1024 * 1024 {
                    return Err(AppError::InvalidInput("启动文件大于 2MB，请手动处理".into()));
                }
                json!({
                    "source": source_key(src),
                    "rawName": fname,
                    "fileBytesHex": bytes_to_hex(&data),
                })
            } else if src == StartupSource::ScheduledTask {
                let tn = validate_task_path(&raw_key)?;
                if tn.starts_with(r"\Microsoft\Windows\") {
                    return Err(AppError::InvalidInput("禁止直接删除微软核心系统计划任务，请使用禁用".into()));
                }
                let out = run_hidden_oem("schtasks.exe", &["/Query", "/TN", &tn, "/XML"])?;
                let xml = if out.code == 0 { Some(out.stdout) } else { None };
                json!({
                    "source": "scheduled_task",
                    "rawKey": tn,
                    "rawName": raw_name,
                    "xml": xml,
                })
            } else {
                return Err(AppError::InvalidInput("UWP 启动项不支持删除，请使用禁用开关".into()));
            }
        };
        #[cfg(not(windows))]
        let before = json!({});

        let needs_elev = matches!(
            src,
            StartupSource::HklmRun
                | StartupSource::HklmRunOnce
                | StartupSource::HklmRunWow64
                | StartupSource::HklmRunOnceWow64
                | StartupSource::FolderCommon
                | StartupSource::ScheduledTask
        );

        Ok(ActionPreview {
            action_id: self.spec().id,
            title: format!("删除自启动：{raw_name}"),
            summary: format!("删除「{raw_name}」({})，已完整备份快照", source_label(src)),
            requires_elevation: needs_elev,
            risk: RiskLevel::High,
            before,
            after: json!({ "deleted": true, "rawName": raw_name }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let (src, raw_key, raw_name) = Self::parse(input)?;
        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            if let Some((hive, subkey, wow64, _approved)) = registry_source_meta(src) {
                if hive == RegHive::Hkcu {
                    reg::delete_value(RegHive::Hkcu, subkey, &raw_name, wow64)?;
                    Ok((
                        format!("已删除「{raw_name}」({})", source_label(src)),
                        json!({ "deleted": true, "rawName": raw_name }),
                        false,
                    ))
                } else {
                    ctx.elevated.execute(ElevatedCommand::SetHklmRunValue {
                        subkey: subkey.into(),
                        wow64_32: wow64,
                        value_name: raw_name.clone(),
                        value: None,
                        is_expand_sz: false,
                    })?;
                    Ok((
                        format!("已删除「{raw_name}」({})", source_label(src)),
                        json!({ "deleted": true, "rawName": raw_name }),
                        true,
                    ))
                }
            } else if src == StartupSource::FolderUser {
                let fname = validate_single_filename(&raw_name)?;
                let dir = user_startup_dir()
                    .ok_or_else(|| AppError::System("无法定位用户启动目录".into()))?;
                fs::remove_file(dir.join(&fname))
                    .map_err(|e| AppError::System(format!("删除启动文件失败: {e}")))?;
                Ok((
                    format!("已删除用户启动文件「{fname}」"),
                    json!({ "deleted": true, "rawName": fname }),
                    false,
                ))
            } else if src == StartupSource::FolderCommon {
                let fname = validate_single_filename(&raw_name)?;
                ctx.elevated
                    .execute(ElevatedCommand::ManageCommonStartupFile {
                        file_name: fname.clone(),
                        restore_bytes_hex: None,
                    })?;
                Ok((
                    format!("已删除公共启动文件「{fname}」"),
                    json!({ "deleted": true, "rawName": fname }),
                    true,
                ))
            } else if src == StartupSource::ScheduledTask {
                let tn = validate_task_path(&raw_key)?;
                if tn.starts_with(r"\Microsoft\Windows\") {
                    return Err(AppError::InvalidInput("禁止删除微软核心系统计划任务".into()));
                }
                ctx.elevated.execute(ElevatedCommand::ScheduledTaskOp {
                    op: "delete".into(),
                    task_path: tn.clone(),
                    xml_content: None,
                })?;
                Ok((
                    format!("已删除计划任务「{raw_name}」"),
                    json!({ "deleted": true, "taskPath": tn }),
                    true,
                ))
            } else {
                Err(AppError::InvalidInput("UWP 启动项不支持删除".into()))
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, src, raw_key, raw_name);
            Err(AppError::System("仅支持 Windows".into()))
        }
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let src = parse_source(
            snapshot
                .get("source")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 source".into()))?,
        )?;
        let raw_name = snapshot
            .get("rawName")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 rawName".into()))?;

        #[cfg(windows)]
        {
            use crate::core::win_util::reg;
            if let Some((hive, subkey, wow64, approved)) = registry_source_meta(src) {
                let val = snapshot
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::RollbackUnavailable("快照缺少原值".into()))?;
                let is_expand = snapshot
                    .get("isExpandSz")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if hive == RegHive::Hkcu {
                    reg::write_string(RegHive::Hkcu, subkey, raw_name, val, is_expand, wow64)?;
                    if let (Some(ak), Some(hex)) = (
                        approved,
                        snapshot.get("approvedHex").and_then(Value::as_str),
                    ) {
                        let _ = reg::write_binary(
                            RegHive::Hkcu,
                            ak,
                            raw_name,
                            &hex_to_bytes(hex)?,
                            false,
                        );
                    }
                    Ok((
                        format!("已从快照还原自启动项「{raw_name}」"),
                        json!({ "restored": raw_name }),
                        false,
                    ))
                } else {
                    ctx.elevated.execute(ElevatedCommand::SetHklmRunValue {
                        subkey: subkey.into(),
                        wow64_32: wow64,
                        value_name: raw_name.into(),
                        value: Some(val.into()),
                        is_expand_sz: is_expand,
                    })?;
                    if let (Some(ak), Some(hex)) = (
                        approved,
                        snapshot.get("approvedHex").and_then(Value::as_str),
                    ) {
                        let _ = ctx.elevated.execute(ElevatedCommand::SetHklmStartupApproved {
                            subkey: ak.into(),
                            value_name: raw_name.into(),
                            bytes_hex: Some(hex.into()),
                        });
                    }
                    Ok((
                        format!("已从快照还原系统自启动项「{raw_name}」"),
                        json!({ "restored": raw_name }),
                        true,
                    ))
                }
            } else if src == StartupSource::FolderUser {
                let fname = validate_single_filename(raw_name)?;
                let hex = snapshot
                    .get("fileBytesHex")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::RollbackUnavailable("快照缺少文件字节".into()))?;
                let dir = user_startup_dir()
                    .ok_or_else(|| AppError::System("无法定位用户启动目录".into()))?;
                fs::write(dir.join(&fname), hex_to_bytes(hex)?)
                    .map_err(|e| AppError::System(format!("还原启动文件失败: {e}")))?;
                Ok((
                    format!("已还原用户启动文件「{fname}」"),
                    json!({ "restored": fname }),
                    false,
                ))
            } else if src == StartupSource::FolderCommon {
                let fname = validate_single_filename(raw_name)?;
                let hex = snapshot
                    .get("fileBytesHex")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::RollbackUnavailable("快照缺少文件字节".into()))?;
                ctx.elevated
                    .execute(ElevatedCommand::ManageCommonStartupFile {
                        file_name: fname.clone(),
                        restore_bytes_hex: Some(hex.into()),
                    })?;
                Ok((
                    format!("已还原公共启动文件「{fname}」"),
                    json!({ "restored": fname }),
                    true,
                ))
            } else if src == StartupSource::ScheduledTask {
                let tn = snapshot
                    .get("rawKey")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::RollbackUnavailable("快照缺少任务路径".into()))?;
                let xml = snapshot
                    .get("xml")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        AppError::RollbackUnavailable("删除前未能读取该任务的 XML（需要管理员权限导出）".into())
                    })?;
                ctx.elevated.execute(ElevatedCommand::ScheduledTaskOp {
                    op: "register_xml".into(),
                    task_path: tn.into(),
                    xml_content: Some(xml.into()),
                })?;
                Ok((
                    format!("已从 XML 快照还原计划任务「{raw_name}」"),
                    json!({ "restored": tn }),
                    true,
                ))
            } else {
                Err(AppError::RollbackUnavailable("不支持回滚".into()))
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, src, raw_name);
            Err(AppError::System("仅支持 Windows".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlists_block_arbitrary_registry_and_paths() {
        assert!(is_allowed_run_subkey(RUN_SUBKEY));
        assert!(is_allowed_run_subkey(RUN_ONCE_SUBKEY));
        assert!(!is_allowed_run_subkey(r"SYSTEM\CurrentControlSet\Services"));

        assert!(is_allowed_approved_subkey(APPROVED_RUN));
        assert!(!is_allowed_approved_subkey(r"Software\Evil"));

        assert!(validate_single_filename("app.lnk").is_ok());
        assert!(validate_single_filename("desktop.ini").is_err());
        assert!(validate_single_filename("..\\evil.exe").is_err());

        assert!(validate_task_path(r"\PCControl\Startup\Test").is_ok());
        assert!(validate_task_path(r"PCControl\NoLeadingSlash").is_err());
        assert!(validate_task_path(r"\PCControl\..\Other").is_err());
    }

    #[test]
    fn logon_task_xml_escapes_special_chars() {
        let xml = build_logon_startup_task_xml(
            "A & B <test>",
            r"C:\Apps\My & Tool\app.exe",
            "--flag=\"1\"",
            r"C:\Apps",
            30,
            true,
        );
        assert!(xml.contains("A &amp; B &lt;test&gt;"));
        assert!(xml.contains("<Delay>PT30S</Delay>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
    }
}
