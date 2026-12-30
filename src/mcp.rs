//! Offline tool-call fixtures. This module does not contact an MCP server.

use std::fmt;

pub trait Connector {
    fn call(&self, tool: &str, args: &str) -> Result<String, CallError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallError {
    InvalidArgs,
    UnknownTool,
    Failed,
    TimedOut,
}

impl fmt::Display for CallError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::InvalidArgs => "invalid_args",
            Self::UnknownTool => "unknown_tool",
            Self::Failed => "tool_failed",
            Self::TimedOut => "timeout",
        })
    }
}

pub struct FixtureConnector;

impl Connector for FixtureConnector {
    fn call(&self, tool: &str, args: &str) -> Result<String, CallError> {
        if !matches!(tool, "fixture.echo" | "fixture.fail") {
            return Err(CallError::UnknownTool);
        }
        if args.trim().is_empty() || args.contains(['\r', '\n']) {
            return Err(CallError::InvalidArgs);
        }
        match tool {
            "fixture.echo" => Ok(format!("fixture.echo: {args}")),
            "fixture.fail" if args == "timeout" => Err(CallError::TimedOut),
            "fixture.fail" => Err(CallError::Failed),
            _ => Err(CallError::UnknownTool),
        }
    }
}

pub fn demo_call(tool: &str, args: &str) -> Result<String, String> {
    FixtureConnector
        .call(tool, args)
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_tool_has_a_deterministic_receipt() {
        let receipt = demo_call("fixture.echo", "sample");
        assert_eq!(receipt.as_deref(), Ok("fixture.echo: sample"));
        assert_eq!(receipt, demo_call("fixture.echo", "sample"));
    }

    #[test]
    fn invalid_arguments_do_not_start_a_call() {
        for invalid in ["", "  ", "foo\nbar", "foo\rbar"] {
            assert_eq!(
                demo_call("fixture.echo", invalid),
                Err("invalid_args".into())
            );
        }
    }

    #[test]
    fn errors_stay_distinct_from_success_and_each_other() {
        assert_eq!(
            demo_call("fixture.fail", "check-project-list"),
            Err("tool_failed".into())
        );
        assert_eq!(demo_call("fixture.fail", "timeout"), Err("timeout".into()));
        assert_eq!(demo_call("other.tool", ""), Err("unknown_tool".into()));
    }
}
