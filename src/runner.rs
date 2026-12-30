//! Runs one already-authorized task against an owner-configured MCP peer.
//! Transport errors are not evidence that a side effect did not happen.

use crate::{
    json::{self, Value},
    mcp_stdio::Session,
    memory::Memory,
    model,
    workflow::{Task, Workflow},
};
use std::{collections::BTreeMap, net::SocketAddrV4, path::Path, time::Duration};

pub struct Config<'a> {
    pub executable: &'a Path,
    pub executable_args: &'a [&'a str],
    pub enabled_tools: &'a [&'a str],
    pub mcp_timeout: Duration,
    pub model_addr: SocketAddrV4,
    pub model_name: &'a str,
    pub model_timeout: Duration,
}

pub struct RunReport {
    pub task: Task,
    pub memory_error: Option<String>,
}

/// Only accepted tasks may run. The caller supplies an argument validator that
/// enforces scope and the owner's per-tool argument policy.
pub fn run_once(
    config: &Config<'_>,
    memory: &mut Memory,
    tasks: &mut Workflow,
    scope: &str,
    id: u64,
    validate_args: impl FnOnce(&str, &Value) -> Result<(), String>,
) -> Result<RunReport, String> {
    let task = tasks.get(scope, id).ok_or("task not found")?;
    if task.state != "accepted" {
        return Err(format!("expected accepted task, found {}", task.state));
    }
    if config.enabled_tools.is_empty() || config.enabled_tools.iter().any(|t| t.trim().is_empty()) {
        return Err("explicit tool allowlist required".into());
    }
    if !config.model_addr.ip().is_loopback()
        || config.model_addr.port() == 0
        || config.model_name.trim().is_empty()
        || config.model_timeout.is_zero()
    {
        return Err("explicit local model and positive timeout required".into());
    }

    let recalled = memory.search(scope, &task.title, 4)?;
    let mut peer = Session::spawn(
        config.executable,
        config.executable_args,
        config.mcp_timeout,
    )?;
    let catalog = list_allowed(&mut peer, config.enabled_tools)?;
    let proposal = model::decide_with_catalog(
        config.model_addr,
        config.model_name,
        &task.title,
        &recalled,
        config.enabled_tools,
        Some(&catalog),
        config.model_timeout,
    )?;
    let args = json::parse(&proposal.args_json)?;
    validate_args(&proposal.tool, &args)?;
    // Persist before emission. A crash now leaves a dispatched task that cannot
    // execute again until independently reconciled.
    tasks.dispatch(scope, id, &proposal.tool)?;
    let settlement = match peer.tools_call(&proposal.tool, &proposal.args_json) {
        Ok(receipt) if verified_mcp_success(&receipt) => tasks.settle(scope, id, true, &receipt),
        Ok(_) => tasks.mark_unverified(
            scope,
            id,
            "Tool returned a malformed receipt; reconcile before any new action",
        ),
        Err(error) => tasks.mark_unverified(
            scope,
            id,
            if error.contains("timed out") || error.contains("MCP timeout") {
                "Tool response timed out; reconcile before any new action"
            } else {
                "No verified tool receipt; reconcile before any new action"
            },
        ),
    };
    let task = settlement.map_err(|e| {
        format!(
            "tool dispatched; receipt could not be persisted for task #{id}; do not replay: {e}"
        )
    })?;
    let memory_error = if task.state == "unverified" {
        None
    } else {
        task.receipt.as_deref().and_then(|receipt| {
            let excerpt: String = receipt.chars().take(400).collect();
            memory
                .append(
                    scope,
                    &format!(
                        "{} | MCP #{} | {} | {} | {}",
                        task.title, task.id, proposal.tool, task.state, excerpt
                    ),
                )
                .err()
        })
    };
    Ok(RunReport { task, memory_error })
}

pub(crate) fn list_allowed(peer: &mut Session, enabled: &[&str]) -> Result<Value, String> {
    let mut cursor = None;
    let mut allowed = BTreeMap::new();
    for _ in 0..8 {
        let response = json::parse(&peer.tools_list_page(cursor.as_deref())?)?;
        let result = response.get("result").ok_or("invalid MCP catalog result")?;
        collect_allowed(&mut allowed, result, enabled)?;
        match result.get("nextCursor") {
            None => {
                if !enabled.iter().all(|name| allowed.contains_key(*name)) {
                    return Err("MCP catalog is missing an enabled tool".into());
                }
                return Ok(Value::Array(allowed.into_values().collect()));
            }
            Some(Value::String(next)) if !next.is_empty() && Some(next) != cursor.as_ref() => {
                cursor = Some(next.clone());
            }
            _ => return Err("invalid MCP catalog cursor".into()),
        }
    }
    Err("MCP catalog page limit reached".into())
}

fn collect_allowed(
    allowed: &mut BTreeMap<String, Value>,
    result: &Value,
    enabled: &[&str],
) -> Result<(), String> {
    let listed = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or("invalid MCP tool list")?;
    for tool in listed {
        let name = tool
            .get("name")
            .and_then(Value::as_str)
            .ok_or("missing MCP tool name")?;
        if !enabled.contains(&name) {
            continue;
        }
        let schema = tool
            .get("inputSchema")
            .filter(|v| matches!(v, Value::Object(_)))
            .ok_or("enabled MCP tool lacks an object input schema")?;
        let mut visible = BTreeMap::from([
            ("name".into(), Value::String(name.into())),
            ("inputSchema".into(), schema.clone()),
        ]);
        if let Some(Value::String(description)) = tool.get("description") {
            visible.insert("description".into(), Value::String(description.clone()));
        }
        if allowed
            .insert(name.into(), Value::Object(visible))
            .is_some()
        {
            return Err("duplicate enabled MCP tool name".into());
        }
    }
    Ok(())
}

pub(crate) fn verified_mcp_success(receipt: &str) -> bool {
    let Ok(parsed) = json::parse(receipt) else {
        return false;
    };
    if parsed.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || parsed.get("error").is_some()
        || parsed.get("method").is_some()
        || !matches!(parsed.get("id"),Some(Value::Number(n)) if n.parse::<u64>().is_ok_and(|id|id>0))
    {
        return false;
    }
    let Some(result) = parsed.get("result") else {
        return false;
    };
    if result.get("content").and_then(Value::as_array).is_none() {
        return false;
    }
    matches!(result.get("isError"), None | Some(Value::Bool(false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_exposes_only_configured_tools_and_needed_fields() {
        let listed = json::parse(r#"{"tools":[
            {"name":"read","inputSchema":{"type":"object"},"description":"read a record","anything":true},
            {"name":"secret","inputSchema":{"type":"object"}}
        ]}"#).unwrap();
        let mut methods = BTreeMap::new();
        collect_allowed(&mut methods, &listed, &["read"]).unwrap();
        assert_eq!(methods.len(), 1);
        assert!(methods["read"].get("anything").is_none());
        assert!(collect_allowed(&mut methods, &listed, &["read"]).is_err());
    }

    #[test]
    fn only_success_can_settle_without_reconciliation() {
        for value in ["true", "null", "1", r#""false""#, "false"] {
            let receipt = format!(
                r#"{{"jsonrpc":"2.0","id":4,"result":{{"isError":{},"content":[]}}}}"#,
                value
            );
            assert_eq!(verified_mcp_success(&receipt), value == "false");
            assert!(!verified_mcp_success(&format!("MCP tool error: {receipt}")));
        }
    }
}
