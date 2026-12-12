use std::collections::HashSet;

use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::types::{ActionPreview, ActionSpec, ElevatedCommand, EnvVarEntry, RegHive, RiskLevel};
use crate::core::win_util::{broadcast_setting_change, expand_env_vars, reg};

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

// ==================== Complete Context Menu Manager (Delegated to core::context_menu) ====================

pub use crate::core::context_menu::{
    is_allowed_context_menu_subkey, list_context_menu_items, set_hklm_context_menu_direct,
    ContextMenuToggleAction,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_env_names() {
        assert_eq!(validate_env_name("JAVA_HOME").unwrap(), "JAVA_HOME");
        assert!(validate_env_name("").is_err());
        assert!(validate_env_name("A=B").is_err());
    }
}
