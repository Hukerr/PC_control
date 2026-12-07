use std::collections::HashSet;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::types::{
    ActionPreview, ActionSpec, ContextMenuItem, ElevatedCommand, EnvVarEntry, RegHive, RiskLevel,
};
use crate::core::win_util::{self, broadcast_setting_change, expand_env_vars, reg};

const SYSTEM_ENV_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
const PROTECTED_SYSTEM_VARS: &[&str] = &[
    "PATH",
    "COMSPEC",
    "OS",
    "PATHEXT",
    "WINDIR",
    "SYSTEMROOT",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "TEMP",
    "TMP",
];

// ==================== Full Environment Variables Editor ====================

pub fn validate_env_name(name: &str) -> AppResult<String> {
    let clean = name.trim();
    if clean.is_empty() || clean.len() > 128 {
        return Err(AppError::InvalidInput("环境变量名不能为空且不超过 128 字符".into()));
    }
    if clean.chars().any(|c| c.is_control() || c == '=' || c == '\0') {
        return Err(AppError::InvalidInput("环境变量名不能包含 '=' 或控制字符".into()));
    }
    Ok(clean.to_string())
}

pub fn list_all_env_vars() -> AppResult<Vec<EnvVarEntry>> {
    let sys_raw = reg::enum_string_values(RegHive::Hklm, SYSTEM_ENV_KEY, false);
    let user_raw = reg::enum_string_values(RegHive::Hkcu, "Environment", false);

    let sys_names: HashSet<String> = sys_raw
        .iter()
        .map(|r| r.name.to_ascii_uppercase())
        .collect();

    let mut out = Vec::new();
    for r in user_raw {
        if r.name.trim().is_empty() {
            continue;
        }
        let overrides = sys_names.contains(&r.name.to_ascii_uppercase())
            && !r.name.eq_ignore_ascii_case("Path");
        out.push(EnvVarEntry {
            expanded: expand_env_vars(&r.value),
            name: r.name,
            value: r.value,
            is_expand_sz: r.is_expand_sz,
            scope: "user".into(),
            overrides_system: overrides,
        });
    }
    for r in sys_raw {
        if r.name.trim().is_empty() {
            continue;
        }
        out.push(EnvVarEntry {
            expanded: expand_env_vars(&r.value),
            name: r.name,
            value: r.value,
            is_expand_sz: r.is_expand_sz,
            scope: "system".into(),
            overrides_system: false,
        });
    }
    out.sort_by(|a, b| {
        a.scope
            .cmp(&b.scope)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(out)
}

pub fn set_system_env_var_direct(
    name: &str,
    value: Option<&str>,
    is_expand_sz: bool,
) -> AppResult<Value> {
    let clean = validate_env_name(name)?;
    match value {
        Some(v) => {
            if v.len() > 32767 {
                return Err(AppError::InvalidInput("环境变量值超过 32767 字符上限".into()));
            }
            if clean.eq_ignore_ascii_case("Path") && v.trim().is_empty() {
                return Err(AppError::InvalidInput("禁止清空系统 PATH".into()));
            }
            reg::write_string(RegHive::Hklm, SYSTEM_ENV_KEY, &clean, v, is_expand_sz, false)?;
            broadcast_setting_change("Environment");
            Ok(json!({ "scope": "system", "name": clean, "set": true }))
        }
        None => {
            if PROTECTED_SYSTEM_VARS
                .iter()
                .any(|&p| p.eq_ignore_ascii_case(&clean))
            {
                return Err(AppError::InvalidInput(format!(
                    "系统核心环境变量 {clean} 受保护，禁止直接删除"
                )));
            }
            reg::delete_value(RegHive::Hklm, SYSTEM_ENV_KEY, &clean, false)?;
            broadcast_setting_change("Environment");
            Ok(json!({ "scope": "system", "name": clean, "deleted": true }))
        }
    }
}

pub struct EnvVarSetAction;

impl ActionHandler for EnvVarSetAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "tweaks.env.set".into(),
            module: "system".into(),
            title: "新增或修改环境变量".into(),
            description: "写入用户或系统环境变量并广播 WM_SETTINGCHANGE，自动备份原值可回滚".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let scope = if input.get("scope").and_then(Value::as_str) == Some("system") {
            "system"
        } else {
            "user"
        };
        let name = validate_env_name(
            input
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少变量名 name".into()))?,
        )?;
        let value = input
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少变量值 value".into()))?;
        if value.len() > 32767 {
            return Err(AppError::InvalidInput("环境变量值超过 32767 字符上限".into()));
        }
        let is_expand = input
            .get("isExpandSz")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| value.contains('%'));
        let prev = if scope == "system" {
            reg::read_string(RegHive::Hklm, SYSTEM_ENV_KEY, &name, false)
        } else {
            reg::read_string(RegHive::Hkcu, "Environment", &name, false)
        };
        let changed = match &prev {
            Some((ov, oe)) => ov != value || *oe != is_expand,
            None => true,
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!(
                "{}{}环境变量 {name}",
                if prev.is_some() { "修改" } else { "新增" },
                if scope == "system" { "系统" } else { "用户" }
            ),
            requires_elevation: scope == "system",
            risk: if scope == "system" {
                RiskLevel::Elevated
            } else {
                RiskLevel::Safe
            },
            before: json!({
                "scope": scope,
                "name": name,
                "existed": prev.is_some(),
                "value": prev.as_ref().map(|(v, _)| v.clone()),
                "isExpandSz": prev.as_ref().map(|(_, e)| *e).unwrap_or(false),
            }),
            after: json!({ "scope": scope, "name": name, "value": value, "isExpandSz": is_expand }),
            changed,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let scope = if input.get("scope").and_then(Value::as_str) == Some("system") {
            "system"
        } else {
            "user"
        };
        let name = validate_env_name(
            input
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少变量名 name".into()))?,
        )?;
        let value = input
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少变量值 value".into()))?;
        let is_expand = input
            .get("isExpandSz")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| value.contains('%'));

        let used_elev = if scope == "system" {
            ctx.elevated.execute(ElevatedCommand::SetSystemEnvVar {
                name: name.clone(),
                value: Some(value.to_string()),
                is_expand_sz: is_expand,
            })?;
            true
        } else {
            reg::write_string(RegHive::Hkcu, "Environment", &name, value, is_expand, false)?;
            broadcast_setting_change("Environment");
            false
        };
        Ok((
            format!(
                "已保存{}环境变量 {name}（新打开的终端与程序立即生效）",
                if scope == "system" { "系统" } else { "用户" }
            ),
            json!({ "scope": scope, "name": name, "value": value, "isExpandSz": is_expand }),
            used_elev,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let scope = snapshot.get("scope").and_then(Value::as_str).unwrap_or("user");
        let name = snapshot
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少变量名".into()))?;
        let existed = snapshot.get("existed").and_then(Value::as_bool).unwrap_or(false);
        let prev_val = snapshot.get("value").and_then(Value::as_str);
        let prev_exp = snapshot
            .get("isExpandSz")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let used_elev = if scope == "system" {
            ctx.elevated.execute(ElevatedCommand::SetSystemEnvVar {
                name: name.to_string(),
                value: if existed { prev_val.map(str::to_string) } else { None },
                is_expand_sz: prev_exp,
            })?;
            true
        } else {
            if existed {
                reg::write_string(
                    RegHive::Hkcu,
                    "Environment",
                    name,
                    prev_val.unwrap_or(""),
                    prev_exp,
                    false,
                )?;
            } else {
                reg::delete_value(RegHive::Hkcu, "Environment", name, false)?;
            }
            broadcast_setting_change("Environment");
            false
        };
        Ok((
            format!("已回滚环境变量 {name}"),
            snapshot.clone(),
            used_elev,
        ))
    }
}

pub struct EnvVarDeleteAction;

impl ActionHandler for EnvVarDeleteAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "tweaks.env.delete".into(),
            module: "system".into(),
            title: "删除环境变量".into(),
            description: "删除指定用户或系统环境变量（核心系统变量已加锁保护，支持快照回滚）".into(),
            risk: RiskLevel::High,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let scope = if input.get("scope").and_then(Value::as_str) == Some("system") {
            "system"
        } else {
            "user"
        };
        let name = validate_env_name(
            input
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少变量名 name".into()))?,
        )?;
        if scope == "system"
            && PROTECTED_SYSTEM_VARS
                .iter()
                .any(|&p| p.eq_ignore_ascii_case(&name))
        {
            return Err(AppError::InvalidInput(format!(
                "系统核心变量 {name} 受保护，禁止删除"
            )));
        }
        let prev = if scope == "system" {
            reg::read_string(RegHive::Hklm, SYSTEM_ENV_KEY, &name, false)
        } else {
            reg::read_string(RegHive::Hkcu, "Environment", &name, false)
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("删除{}环境变量 {name}", if scope == "system" { "系统" } else { "用户" }),
            requires_elevation: scope == "system",
            risk: RiskLevel::High,
            before: json!({
                "scope": scope,
                "name": name,
                "existed": prev.is_some(),
                "value": prev.as_ref().map(|(v, _)| v.clone()),
                "isExpandSz": prev.as_ref().map(|(_, e)| *e).unwrap_or(false),
            }),
            after: json!({ "scope": scope, "name": name, "deleted": true }),
            changed: prev.is_some(),
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let scope = if input.get("scope").and_then(Value::as_str) == Some("system") {
            "system"
        } else {
            "user"
        };
        let name = validate_env_name(
            input
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少变量名 name".into()))?,
        )?;
        let used_elev = if scope == "system" {
            ctx.elevated.execute(ElevatedCommand::SetSystemEnvVar {
                name: name.clone(),
                value: None,
                is_expand_sz: false,
            })?;
            true
        } else {
            reg::delete_value(RegHive::Hkcu, "Environment", &name, false)?;
            broadcast_setting_change("Environment");
            false
        };
        Ok((
            format!("已删除{}环境变量 {name}", if scope == "system" { "系统" } else { "用户" }),
            json!({ "scope": scope, "name": name, "deleted": true }),
            used_elev,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let scope = snapshot.get("scope").and_then(Value::as_str).unwrap_or("user");
        let name = snapshot
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少变量名".into()))?;
        let val = snapshot
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少原变量值".into()))?;
        let exp = snapshot
            .get("isExpandSz")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let used_elev = if scope == "system" {
            ctx.elevated.execute(ElevatedCommand::SetSystemEnvVar {
                name: name.to_string(),
                value: Some(val.to_string()),
                is_expand_sz: exp,
            })?;
            true
        } else {
            reg::write_string(RegHive::Hkcu, "Environment", name, val, exp, false)?;
            broadcast_setting_change("Environment");
            false
        };
        Ok((format!("已恢复环境变量 {name}"), snapshot.clone(), used_elev))
    }
}

// ==================== Complete Context Menu Manager ====================

const SHELL_ALLOWED_BASES: &[(&str, &str, &str)] = &[
    ("file", "右键文件", r"Software\Classes\*\shell"),
    ("folder", "右键文件夹", r"Software\Classes\Directory\shell"),
    (
        "background",
        "文件夹空白处",
        r"Software\Classes\Directory\Background\shell",
    ),
    ("drive", "右键磁盘驱动器", r"Software\Classes\Drive\shell"),
    (
        "desktop",
        "桌面空白处",
        r"Software\Classes\DesktopBackground\shell",
    ),
];

const BUILTIN_VERBS: &[&str] = &[
    "open",
    "opennewprocess",
    "opennewtab",
    "opennewwindow",
    "explore",
    "find",
    "cmd",
    "powershell",
    "pintohome",
    "runas",
    "runasuser",
    "format",
    "display",
    "personalize",
    "manage",
    "updateencryptionSettings",
];

pub fn is_allowed_context_menu_subkey(subkey: &str) -> bool {
    let lower = subkey.to_ascii_lowercase();
    if lower.contains("..") || lower.contains('/') || lower.chars().any(char::is_control) {
        return false;
    }
    for &(_, _, base) in SHELL_ALLOWED_BASES {
        let prefix = format!("{}\\", base.to_ascii_lowercase());
        if let Some(rest) = lower.strip_prefix(&prefix) {
            // Exactly one verb key depth (no arbitrary nested keys)
            if !rest.is_empty() && !rest.contains('\\') {
                return true;
            }
        }
    }
    false
}

fn friendly_verb_desc(key_name: &str, group_label: &str, is_sys: bool) -> String {
    let kl = key_name.to_ascii_lowercase();
    if kl.contains("vscode") || kl.contains("code") {
        return format!("在「{group_label}」时显示“通过 VS Code 打开”。");
    }
    if kl.contains("git") {
        return format!("在「{group_label}」时显示 Git Bash / Git GUI 快捷入口。");
    }
    if kl.contains("terminal") || kl.contains("wt") {
        return format!("在「{group_label}」时显示“在终端中打开”。");
    }
    if kl.contains("bandizip") || kl.contains("7-zip") || kl.contains("winrar") {
        return format!("在「{group_label}」时显示压缩/解压菜单。");
    }
    if kl.contains("notepad") {
        return format!("在「{group_label}」时显示文本编辑器打开入口。");
    }
    if kl.contains("nvidia") || kl.contains("igfx") || kl.contains("amd") {
        return format!("在「{group_label}」时显示显卡控制面板快捷入口。");
    }
    if is_sys {
        format!("Windows 系统自带的「{group_label}」菜单项，不建议随意关闭。")
    } else {
        format!("第三方软件注册的「{group_label}」菜单项，可安全禁用（随时一键恢复）。")
    }
}

fn sendto_dir() -> Option<PathBuf> {
    std::env::var("APPDATA")
        .ok()
        .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\SendTo"))
}

fn winx_dir() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\WinX"))
}

pub fn list_context_menu_items() -> AppResult<Vec<ContextMenuItem>> {
    let mut items = Vec::new();

    // 1. Classic Explorer shell verbs (HKCU + HKLM)
    for (hive, scope_str, needs_elev) in [
        (RegHive::Hkcu, "HKCU", false),
        (RegHive::Hklm, "HKLM", true),
    ] {
        for &(group, group_label, base) in SHELL_ALLOWED_BASES {
            for verb in reg::enum_subkeys(hive, base, false) {
                let subkey = format!("{base}\\{verb}");
                let cmd_key = format!("{subkey}\\command");
                let command = reg::read_string(hive, &cmd_key, "", false)
                    .map(|(v, _)| v)
                    .unwrap_or_default();
                let label = reg::read_string(hive, &subkey, "MUIVerb", false)
                    .or_else(|| reg::read_string(hive, &subkey, "", false))
                    .map(|(v, _)| v.replace('&', "").trim().to_string())
                    .filter(|s| !s.is_empty() && !s.starts_with('@'))
                    .unwrap_or_else(|| verb.clone());
                let disabled = reg::value_exists(hive, &subkey, "LegacyDisable", false);
                let is_sys = BUILTIN_VERBS
                    .iter()
                    .any(|b| b.eq_ignore_ascii_case(&verb))
                    || command.to_ascii_lowercase().contains("\\windows\\system32\\");
                items.push(ContextMenuItem {
                    id: format!("reg|{scope_str}|{subkey}"),
                    group: group.into(),
                    group_label: group_label.into(),
                    label,
                    friendly_desc: friendly_verb_desc(&verb, group_label, is_sys),
                    enabled: !disabled,
                    command,
                    location: format!("{scope_str}\\{subkey}"),
                    scope: scope_str.into(),
                    requires_elevation: needs_elev,
                    is_system_builtin: is_sys,
                });
            }
        }
    }

    // 2. "Send To" folder items (soft-disabled inside `.pccontrol_disabled`)
    if let Some(dir) = sendto_dir() {
        for (folder, enabled) in [(dir.clone(), true), (dir.join(".pccontrol_disabled"), false)] {
            if let Ok(rd) = std::fs::read_dir(&folder) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if !p.is_file() {
                        continue;
                    }
                    let fname = ent.file_name().to_string_lossy().into_owned();
                    if fname.eq_ignore_ascii_case("desktop.ini") {
                        continue;
                    }
                    let stem = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&fname)
                        .to_string();
                    items.push(ContextMenuItem {
                        id: format!("sendto|{fname}"),
                        group: "sendto".into(),
                        group_label: "发送到 (SendTo)".into(),
                        label: stem,
                        friendly_desc: "右键文件 →「发送到」子菜单中的快捷目标，禁用后不会删除原文件。".into(),
                        enabled,
                        command: p.to_string_lossy().into_owned(),
                        location: folder.to_string_lossy().into_owned(),
                        scope: "USER".into(),
                        requires_elevation: false,
                        is_system_builtin: false,
                    });
                }
            }
        }
    }

    // 3. WinX menu (Win + X power user menu shortcuts)
    if let Some(base) = winx_dir() {
        for group_name in ["Group1", "Group2", "Group3"] {
            let gdir = base.join(group_name);
            let Ok(rd) = std::fs::read_dir(&gdir) else {
                continue;
            };
            for ent in rd.flatten() {
                let p = ent.path();
                if !p.is_file() {
                    continue;
                }
                let fname = ent.file_name().to_string_lossy().into_owned();
                let lower = fname.to_ascii_lowercase();
                let (enabled, clean_name) = if lower.ends_with(".lnk.pccontrol_off") {
                    (false, fname.trim_end_matches(".pccontrol_off").to_string())
                } else if lower.ends_with(".lnk") {
                    (true, fname.clone())
                } else {
                    continue;
                };
                let label = clean_name
                    .trim_end_matches(".lnk")
                    .split_once(" - ")
                    .map(|(_, r)| r.to_string())
                    .unwrap_or_else(|| clean_name.clone());
                items.push(ContextMenuItem {
                    id: format!("winx|{group_name}|{clean_name}"),
                    group: "winx".into(),
                    group_label: "Win+X 开始右键菜单".into(),
                    label,
                    friendly_desc: "右键任务栏“开始”按钮或按 Win+X 弹出的快捷菜单项。".into(),
                    enabled,
                    command: p.to_string_lossy().into_owned(),
                    location: format!("WinX\\{group_name}"),
                    scope: "USER".into(),
                    requires_elevation: false,
                    is_system_builtin: true,
                });
            }
        }
    }

    items.sort_by(|a, b| {
        a.is_system_builtin
            .cmp(&b.is_system_builtin)
            .then_with(|| a.group.cmp(&b.group))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    Ok(items)
}

pub fn set_hklm_context_menu_direct(subkey: &str, enabled: bool) -> AppResult<Value> {
    if !is_allowed_context_menu_subkey(subkey) {
        return Err(AppError::InvalidInput(format!(
            "拒绝修改非右键菜单注册表键: {subkey}"
        )));
    }
    if enabled {
        reg::delete_value(RegHive::Hklm, subkey, "LegacyDisable", false)?;
    } else {
        reg::write_string(RegHive::Hklm, subkey, "LegacyDisable", "", false, false)?;
    }
    Ok(json!({ "subkey": subkey, "enabled": enabled }))
}

fn apply_context_menu_toggle(
    id: &str,
    enabled: bool,
    ctx: &ExecutionContext<'_>,
) -> AppResult<bool> {
    let parts: Vec<&str> = id.splitn(3, '|').collect();
    match parts.first().copied() {
        Some("reg") if parts.len() == 3 => {
            let scope = parts[1];
            let subkey = parts[2];
            if !is_allowed_context_menu_subkey(subkey) {
                return Err(AppError::InvalidInput(format!("非法右键菜单键: {subkey}")));
            }
            if scope == "HKLM" {
                ctx.elevated.execute(ElevatedCommand::ContextMenuOp {
                    subkey: subkey.to_string(),
                    enabled,
                })?;
                Ok(true)
            } else {
                if enabled {
                    reg::delete_value(RegHive::Hkcu, subkey, "LegacyDisable", false)?;
                } else {
                    reg::write_string(RegHive::Hkcu, subkey, "LegacyDisable", "", false, false)?;
                }
                Ok(false)
            }
        }
        Some("sendto") if parts.len() == 2 => {
            let fname = win_util::validate_safe_name(parts[1], 160)?;
            let base = sendto_dir().ok_or_else(|| AppError::System("无法定位 SendTo 目录".into()))?;
            let disabled_dir = base.join(".pccontrol_disabled");
            let active_p = base.join(&fname);
            let off_p = disabled_dir.join(&fname);
            if enabled {
                if off_p.exists() {
                    std::fs::rename(&off_p, &active_p)
                        .map_err(|e| AppError::System(format!("恢复 SendTo 项失败: {e}")))?;
                }
            } else if active_p.exists() {
                std::fs::create_dir_all(&disabled_dir)
                    .map_err(|e| AppError::System(format!("创建停用暂存目录失败: {e}")))?;
                std::fs::rename(&active_p, &off_p)
                    .map_err(|e| AppError::System(format!("停用 SendTo 项失败: {e}")))?;
            }
            Ok(false)
        }
        Some("winx") if parts.len() == 3 => {
            let group = parts[1];
            if !matches!(group, "Group1" | "Group2" | "Group3") {
                return Err(AppError::InvalidInput("非法 WinX 分组".into()));
            }
            let fname = win_util::validate_safe_name(parts[2], 160)?;
            let base = winx_dir().ok_or_else(|| AppError::System("无法定位 WinX 目录".into()))?;
            let gdir = base.join(group);
            let active_p = gdir.join(&fname);
            let off_p = gdir.join(format!("{fname}.pccontrol_off"));
            if enabled {
                if off_p.exists() {
                    std::fs::rename(&off_p, &active_p)
                        .map_err(|e| AppError::System(format!("恢复 WinX 项失败: {e}")))?;
                }
            } else if active_p.exists() {
                std::fs::rename(&active_p, &off_p)
                    .map_err(|e| AppError::System(format!("停用 WinX 项失败: {e}")))?;
            }
            Ok(false)
        }
        _ => Err(AppError::InvalidInput(format!("无法识别的右键菜单 ID: {id}"))),
    }
}

pub struct ContextMenuToggleAction;

impl ActionHandler for ContextMenuToggleAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "tweaks.context_menu.toggle".into(),
            module: "system".into(),
            title: "启用/禁用右键菜单项".into(),
            description: "采用软禁用方式（LegacyDisable 或安全暂存）开关右键菜单/发送到/WinX 项，不破坏原注册表且支持一键回滚".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: false,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少菜单项 id".into()))?;
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let label = input.get("label").and_then(Value::as_str).unwrap_or(id);
        let needs_elev = id.starts_with("reg|HKLM|");
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("{}右键菜单项「{label}」", if enabled { "启用" } else { "禁用" }),
            requires_elevation: needs_elev,
            risk: if needs_elev {
                RiskLevel::Elevated
            } else {
                RiskLevel::Safe
            },
            before: json!({ "id": id, "label": label, "enabled": !enabled }),
            after: json!({ "id": id, "label": label, "enabled": enabled }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::InvalidInput("缺少菜单项 id".into()))?;
        let enabled = input
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::InvalidInput("缺少 enabled".into()))?;
        let label = input.get("label").and_then(Value::as_str).unwrap_or(id);
        let used_elev = apply_context_menu_toggle(id, enabled, ctx)?;
        let note = if id.starts_with("winx|") {
            "（重启资源管理器后立即生效）"
        } else {
            ""
        };
        Ok((
            format!("已{}右键菜单项「{label}」{note}", if enabled { "启用" } else { "禁用" }),
            json!({ "id": id, "enabled": enabled }),
            used_elev,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let id = snapshot
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少菜单项 id".into()))?;
        let prev = snapshot
            .get("enabled")
            .and_then(Value::as_bool)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 enabled".into()))?;
        let label = snapshot.get("label").and_then(Value::as_str).unwrap_or(id);
        let used_elev = apply_context_menu_toggle(id, prev, ctx)?;
        Ok((
            format!("已还原右键菜单项「{label}」为{}", if prev { "启用" } else { "禁用" }),
            snapshot.clone(),
            used_elev,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_context_menu_subkeys() {
        assert!(is_allowed_context_menu_subkey(r"Software\Classes\*\shell\VSCode"));
        assert!(is_allowed_context_menu_subkey(
            r"Software\Classes\Directory\Background\shell\git_shell"
        ));
        assert!(!is_allowed_context_menu_subkey(
            r"Software\Classes\*\shell\VSCode\command"
        ));
        assert!(!is_allowed_context_menu_subkey(
            r"Software\Microsoft\Windows\CurrentVersion\Run"
        ));
        assert!(!is_allowed_context_menu_subkey(r"Software\Classes\*\shell\..\bad"));
    }

    #[test]
    fn validates_env_names() {
        assert_eq!(validate_env_name("JAVA_HOME").unwrap(), "JAVA_HOME");
        assert!(validate_env_name("").is_err());
        assert!(validate_env_name("A=B").is_err());
    }
}
