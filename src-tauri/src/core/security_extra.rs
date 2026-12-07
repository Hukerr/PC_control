use std::path::Path;

use serde_json::{json, Value};

use crate::core::actions::{ActionHandler, ExecutionContext};
use crate::core::error::{AppError, AppResult};
use crate::core::types::{
    ActionPreview, ActionSpec, DisallowedCertInfo, ElevatedCommand, FileCertPreview, RiskLevel,
};
use crate::core::win_util::{self, ps_quote};

fn extract_cn(subject: &str) -> String {
    for part in subject.split(',') {
        let t = part.trim();
        if let Some(rest) = t.strip_prefix("CN=").or_else(|| t.strip_prefix("cn=")) {
            return rest.trim().trim_matches('"').to_string();
        }
    }
    subject.trim().to_string()
}

pub fn validate_thumbprint(tp: &str) -> AppResult<String> {
    let clean: String = tp
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect::<String>()
        .to_ascii_uppercase();
    if (clean.len() != 40 && clean.len() != 64) || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput("证书指纹格式无效（应为 40 位 SHA-1 十六进制）".into()));
    }
    Ok(clean)
}

pub fn validate_cert_base64(b64: &str) -> AppResult<String> {
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() < 64 || clean.len() > 65536 {
        return Err(AppError::InvalidInput("证书 DER Base64 长度无效".into()));
    }
    if !clean
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    {
        return Err(AppError::InvalidInput("证书 Base64 包含非法字符".into()));
    }
    Ok(clean)
}

pub fn list_disallowed_certs() -> AppResult<Vec<DisallowedCertInfo>> {
    let script = r#"
$list = @()
foreach ($pair in @(@('machine','Cert:\LocalMachine\Disallowed'), @('user','Cert:\CurrentUser\Disallowed'))) {
  $scope = $pair[0]; $path = $pair[1]
  if (Test-Path $path) {
    Get-ChildItem $path -ErrorAction SilentlyContinue | ForEach-Object {
      $list += [PSCustomObject]@{
        thumbprint = [string]$_.Thumbprint
        subject = [string]$_.Subject
        issuer = [string]$_.Issuer
        notAfter = $_.NotAfter.ToString('yyyy-MM-dd')
        scope = $scope
        certBase64 = [Convert]::ToBase64String($_.RawData)
      }
    }
  }
}
@($list) | ConvertTo-Json -Compress
"#;
    let out = win_util::run_powershell_utf8(script)?;
    let trimmed = out.stdout.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let vals: Vec<Value> = match serde_json::from_str::<Value>(trimmed) {
        Ok(Value::Array(a)) => a,
        Ok(v @ Value::Object(_)) => vec![v],
        _ => Vec::new(),
    };
    let mut certs = Vec::new();
    for v in vals {
        let subject = v.get("subject").and_then(Value::as_str).unwrap_or("").to_string();
        certs.push(DisallowedCertInfo {
            thumbprint: v.get("thumbprint").and_then(Value::as_str).unwrap_or("").to_uppercase(),
            friendly_publisher: extract_cn(&subject),
            subject,
            issuer: v.get("issuer").and_then(Value::as_str).unwrap_or("").to_string(),
            not_after: v.get("notAfter").and_then(Value::as_str).unwrap_or("").to_string(),
            scope: v.get("scope").and_then(Value::as_str).unwrap_or("machine").to_string(),
            cert_base64: v.get("certBase64").and_then(Value::as_str).unwrap_or("").to_string(),
        });
    }
    Ok(certs)
}

pub fn inspect_file_cert(raw_path: &str) -> AppResult<FileCertPreview> {
    let clean = raw_path.trim().trim_matches('"');
    let expanded = win_util::expand_env_vars(clean);
    let p = Path::new(&expanded);
    if !p.is_file() {
        return Err(AppError::InvalidInput(format!("文件不存在: {expanded}")));
    }
    let lower = expanded.to_ascii_lowercase();
    let is_cert_file = lower.ends_with(".cer") || lower.ends_with(".crt") || lower.ends_with(".der");
    let qp = ps_quote(&expanded)?;

    let script = if is_cert_file {
        format!(
            r#"
$c = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2({qp})
[PSCustomObject]@{{
  signed = $true
  status = 'CertificateFile'
  subject = [string]$c.Subject
  issuer = [string]$c.Issuer
  thumbprint = [string]$c.Thumbprint
  notAfter = $c.NotAfter.ToString('yyyy-MM-dd')
  certBase64 = [Convert]::ToBase64String($c.RawData)
}} | ConvertTo-Json -Compress
"#
        )
    } else {
        format!(
            r#"
$sig = Get-AuthenticodeSignature -FilePath {qp}
if ($null -eq $sig -or $null -eq $sig.SignerCertificate) {{
  [PSCustomObject]@{{ signed = $false; status = [string]$sig.Status; subject = ''; issuer = ''; thumbprint = ''; notAfter = ''; certBase64 = '' }} | ConvertTo-Json -Compress
}} else {{
  $c = $sig.SignerCertificate
  [PSCustomObject]@{{
    signed = $true
    status = [string]$sig.Status
    subject = [string]$c.Subject
    issuer = [string]$c.Issuer
    thumbprint = [string]$c.Thumbprint
    notAfter = $c.NotAfter.ToString('yyyy-MM-dd')
    certBase64 = [Convert]::ToBase64String($c.RawData)
  }} | ConvertTo-Json -Compress
}}
"#
        )
    };

    let out = win_util::run_powershell_utf8(&script)?;
    if out.code != 0 {
        return Err(AppError::System(format!(
            "读取数字签名失败: {}",
            out.stderr.trim()
        )));
    }
    let v: Value = serde_json::from_str(out.stdout.trim())
        .map_err(|e| AppError::System(format!("解析签名信息失败: {e}")))?;
    let signed = v.get("signed").and_then(Value::as_bool).unwrap_or(false);
    let subject = v.get("subject").and_then(Value::as_str).unwrap_or("").to_string();
    let thumbprint = v
        .get("thumbprint")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_uppercase();
    let publisher = extract_cn(&subject);
    let sub_low = subject.to_ascii_lowercase();
    let is_ms = sub_low.contains("microsoft corporation")
        || sub_low.contains("microsoft windows")
        || sub_low.contains("windows hardware compatibility");
    let existing = list_disallowed_certs().unwrap_or_default();
    let already_blocked = !thumbprint.is_empty()
        && existing.iter().any(|c| c.thumbprint.eq_ignore_ascii_case(&thumbprint));

    Ok(FileCertPreview {
        path: expanded,
        signed,
        status: v.get("status").and_then(Value::as_str).unwrap_or("").to_string(),
        subject,
        friendly_publisher: publisher,
        issuer: v.get("issuer").and_then(Value::as_str).unwrap_or("").to_string(),
        thumbprint,
        not_after: v.get("notAfter").and_then(Value::as_str).unwrap_or("").to_string(),
        cert_base64: v.get("certBase64").and_then(Value::as_str).unwrap_or("").to_string(),
        is_microsoft_warning: is_ms,
        already_blocked,
    })
}

pub fn cert_disallowed_op_direct(
    op: &str,
    thumbprint: Option<&str>,
    cert_base64: Option<&str>,
    scope: &str,
) -> AppResult<Value> {
    let store_loc = if scope == "user" {
        "CurrentUser"
    } else {
        "LocalMachine"
    };
    match op {
        "add" => {
            let b64 = validate_cert_base64(
                cert_base64.ok_or_else(|| AppError::InvalidInput("缺少证书 DER 数据".into()))?,
            )?;
            let qb = ps_quote(&b64)?;
            let script = format!(
                r#"
$bytes = [Convert]::FromBase64String({qb})
$cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2(,$bytes)
$sub = ([string]$cert.Subject).ToLowerInvariant()
if ($sub.Contains('microsoft windows') -or $sub.Contains('microsoft corporation')) {{
  throw '安全拦截：禁止拉黑 Microsoft 官方系统签名证书，否则可能导致系统组件无法运行！'
}}
$store = New-Object System.Security.Cryptography.X509Certificates.X509Store('Disallowed', '{store_loc}')
$store.Open('ReadWrite')
try {{ $store.Add($cert) }} finally {{ $store.Close() }}
[PSCustomObject]@{{ thumbprint = [string]$cert.Thumbprint; subject = [string]$cert.Subject }} | ConvertTo-Json -Compress
"#
            );
            let out = win_util::run_powershell_utf8(&script)?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "拉黑证书失败: {}",
                    out.stderr.trim()
                )));
            }
            let parsed: Value = serde_json::from_str(out.stdout.trim()).unwrap_or_else(|_| json!({ "ok": true }));
            Ok(parsed)
        }
        "remove" => {
            let tp = validate_thumbprint(
                thumbprint.ok_or_else(|| AppError::InvalidInput("缺少证书指纹 thumbprint".into()))?,
            )?;
            let script = format!(
                r#"
$store = New-Object System.Security.Cryptography.X509Certificates.X509Store('Disallowed', '{store_loc}')
$store.Open('ReadWrite')
try {{
  $found = $store.Certificates.Find('FindByThumbprint', '{tp}', $false)
  foreach ($c in $found) {{ $store.Remove($c) }}
  [PSCustomObject]@{{ removed = $found.Count; thumbprint = '{tp}' }} | ConvertTo-Json -Compress
}} finally {{ $store.Close() }}
"#
            );
            let out = win_util::run_powershell_utf8(&script)?;
            if out.code != 0 {
                return Err(AppError::System(format!(
                    "移除拦截证书失败: {}",
                    out.stderr.trim()
                )));
            }
            let parsed: Value = serde_json::from_str(out.stdout.trim()).unwrap_or_else(|_| json!({ "removed": 1 }));
            Ok(parsed)
        }
        _ => Err(AppError::InvalidInput(format!("不支持的证书操作: {op}"))),
    }
}

pub struct CertBlockAction;

impl ActionHandler for CertBlockAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.cert.block".into(),
            module: "security".into(),
            title: "拉黑软件签名证书（流氓拦截）".into(),
            description: "将指定发布者证书加入系统「不受信任的证书」存储，阻止该厂商签名程序安装或运行（禁止拉黑微软官方证书，支持一键回滚）".into(),
            risk: RiskLevel::High,
            requires_elevation: true,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let b64 = validate_cert_base64(
            input
                .get("certBase64")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少证书 certBase64".into()))?,
        )?;
        let tp = validate_thumbprint(
            input
                .get("thumbprint")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少证书 thumbprint".into()))?,
        )?;
        let publisher = input
            .get("publisher")
            .and_then(Value::as_str)
            .unwrap_or("未知发布者");
        let scope = if input.get("scope").and_then(Value::as_str) == Some("user") {
            "user"
        } else {
            "machine"
        };
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("将发布者「{publisher}」的签名证书加入不信任列表"),
            requires_elevation: scope == "machine",
            risk: RiskLevel::High,
            before: json!({ "thumbprint": tp, "scope": scope, "publisher": publisher, "blocked": false }),
            after: json!({ "thumbprint": tp, "scope": scope, "len": b64.len(), "blocked": true }),
            changed: true,
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let b64 = validate_cert_base64(
            input
                .get("certBase64")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少证书 certBase64".into()))?,
        )?;
        let tp = validate_thumbprint(
            input
                .get("thumbprint")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少证书 thumbprint".into()))?,
        )?;
        let publisher = input
            .get("publisher")
            .and_then(Value::as_str)
            .unwrap_or("未知发布者");
        let scope = if input.get("scope").and_then(Value::as_str) == Some("user") {
            "user"
        } else {
            "machine"
        };
        let used_elev = if scope == "machine" {
            ctx.elevated.execute(ElevatedCommand::CertDisallowedOp {
                op: "add".into(),
                thumbprint: Some(tp.clone()),
                cert_base64: Some(b64),
            })?;
            true
        } else {
            cert_disallowed_op_direct("add", Some(&tp), Some(&b64), "user")?;
            false
        };
        Ok((
            format!("已拦截发布者「{publisher}」的签名证书（可随时在列表或审计页一键撤销）"),
            json!({ "thumbprint": tp, "scope": scope, "publisher": publisher }),
            used_elev,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let tp = snapshot
            .get("thumbprint")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::RollbackUnavailable("快照缺少 thumbprint".into()))?;
        let scope = snapshot
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("machine");
        let used_elev = if scope == "machine" {
            ctx.elevated.execute(ElevatedCommand::CertDisallowedOp {
                op: "remove".into(),
                thumbprint: Some(tp.to_string()),
                cert_base64: None,
            })?;
            true
        } else {
            cert_disallowed_op_direct("remove", Some(tp), None, "user")?;
            false
        };
        Ok((
            format!("已撤销对证书 {tp} 的拦截"),
            json!({ "thumbprint": tp, "removed": true }),
            used_elev,
        ))
    }
}

pub struct CertUnblockAction;

impl ActionHandler for CertUnblockAction {
    fn spec(&self) -> ActionSpec {
        ActionSpec {
            id: "security.cert.unblock".into(),
            module: "security".into(),
            title: "解除证书拦截".into(),
            description: "从「不受信任的证书」存储移除该证书（自动备份原始证书数据以便回滚）".into(),
            risk: RiskLevel::Elevated,
            requires_elevation: true,
            reversible: true,
        }
    }

    fn read_state(&self, _ctx: &ExecutionContext<'_>) -> AppResult<Value> {
        Ok(json!({}))
    }

    fn preview(&self, input: &Value, _ctx: &ExecutionContext<'_>) -> AppResult<ActionPreview> {
        let tp = validate_thumbprint(
            input
                .get("thumbprint")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少 thumbprint".into()))?,
        )?;
        let scope = if input.get("scope").and_then(Value::as_str) == Some("user") {
            "user"
        } else {
            "machine"
        };
        let cur = list_disallowed_certs().unwrap_or_default();
        let found = cur
            .into_iter()
            .find(|c| c.thumbprint.eq_ignore_ascii_case(&tp) && c.scope == scope);
        let publisher = found
            .as_ref()
            .map(|c| c.friendly_publisher.clone())
            .unwrap_or_else(|| tp.clone());
        Ok(ActionPreview {
            action_id: self.spec().id,
            title: self.spec().title,
            summary: format!("解除对发布者「{publisher}」证书的拦截"),
            requires_elevation: scope == "machine",
            risk: RiskLevel::Elevated,
            before: json!({
                "thumbprint": tp,
                "scope": scope,
                "publisher": publisher,
                "certBase64": found.as_ref().map(|c| c.cert_base64.clone()).unwrap_or_default(),
            }),
            after: json!({ "thumbprint": tp, "removed": true }),
            changed: found.is_some(),
        })
    }

    fn apply(&self, input: &Value, ctx: &ExecutionContext<'_>) -> AppResult<(String, Value, bool)> {
        let tp = validate_thumbprint(
            input
                .get("thumbprint")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::InvalidInput("缺少 thumbprint".into()))?,
        )?;
        let scope = if input.get("scope").and_then(Value::as_str) == Some("user") {
            "user"
        } else {
            "machine"
        };
        let used_elev = if scope == "machine" {
            ctx.elevated.execute(ElevatedCommand::CertDisallowedOp {
                op: "remove".into(),
                thumbprint: Some(tp.clone()),
                cert_base64: None,
            })?;
            true
        } else {
            cert_disallowed_op_direct("remove", Some(&tp), None, "user")?;
            false
        };
        Ok((
            format!("已解除证书 {tp} 的拦截"),
            json!({ "thumbprint": tp, "scope": scope }),
            used_elev,
        ))
    }

    fn rollback(
        &self,
        snapshot: &Value,
        ctx: &ExecutionContext<'_>,
    ) -> AppResult<(String, Value, bool)> {
        let b64 = snapshot
            .get("certBase64")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::RollbackUnavailable("快照未保存原始证书数据".into()))?;
        let scope = snapshot
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("machine");
        let used_elev = if scope == "machine" {
            ctx.elevated.execute(ElevatedCommand::CertDisallowedOp {
                op: "add".into(),
                thumbprint: None,
                cert_base64: Some(b64.to_string()),
            })?;
            true
        } else {
            cert_disallowed_op_direct("add", None, Some(b64), "user")?;
            false
        };
        Ok(("已重新加回被解除的拦截证书".into(), snapshot.clone(), used_elev))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_thumbprint_and_cn() {
        assert_eq!(
            validate_thumbprint("aa:bb:cc:dd:ee:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee")
                .unwrap(),
            "AABBCCDDEE00112233445566778899AABBCCDDEE"
        );
        assert!(validate_thumbprint("too_short").is_err());
        assert_eq!(
            extract_cn("CN=\"Example Soft Ltd.\", O=Example, C=CN"),
            "Example Soft Ltd."
        );
    }
}
