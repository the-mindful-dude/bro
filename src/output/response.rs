use super::{contract::CommandOutput, report::CommandReport};
use crate::utils::time::unix_timestamp_ms;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandResponse {
    pub schema_version: u32,
    pub exit_code: i32,
    pub stdout: Vec<String>,
    pub stderr: Vec<String>,
    pub data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<CommandOutput>,
    pub metadata: ResponseMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponseMetadata {
    pub command: String,
    pub cwd: String,
    pub started_at_unix_ms: u64,
    pub finished_at_unix_ms: u64,
    pub duration_ms: u64,
}

impl CommandResponse {
    pub fn from_report(
        command: impl Into<String>,
        cwd: impl Into<String>,
        started_at_unix_ms: u64,
        duration_ms: u64,
        report: &CommandReport,
    ) -> Self {
        Self {
            schema_version: 1,
            exit_code: report.exit_code,
            stdout: report.stdout(),
            stderr: report.stderr(),
            data: report.data.clone(),
            output: report.output.clone(),
            metadata: ResponseMetadata {
                command: command.into(),
                cwd: cwd.into(),
                started_at_unix_ms,
                finished_at_unix_ms: unix_timestamp_ms(),
                duration_ms,
            },
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::report::CommandReport;

    #[test]
    fn serializes_the_shared_response_envelope() {
        let mut report = CommandReport::empty();
        report.success("created file");
        report.error("one path failed");
        report.output = Some(CommandOutput::filesystem([super::super::filesystem::ResourceRef::new("/workspace/a.txt", super::super::filesystem::ResourceType::File)]));

        let response = CommandResponse::from_report(
            "create",
            "/workspace",
            1_798_120_000_000,
            12,
            &report,
        );

        let value = serde_json::to_value(response).expect("response should serialize");

        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["exit_code"], 1);
        assert_eq!(value["stdout"][0], "created file");
        assert_eq!(value["stderr"][0], "one path failed");
        assert_eq!(value["metadata"]["command"], "create");
        assert_eq!(value["metadata"]["cwd"], "/workspace");
        assert_eq!(value["output"]["schema_version"], 2);
        assert_eq!(value["output"]["resources"][0]["resource_type"], "file");
        assert!(value["metadata"]["finished_at_unix_ms"].is_number());
        let legacy = serde_json::json!({
            "schema_version": 1, "exit_code": 0, "stdout": [], "stderr": [], "data": null,
            "metadata": { "command": "list", "cwd": ".", "started_at_unix_ms": 1, "finished_at_unix_ms": 2, "duration_ms": 1 }
        });
        let decoded: CommandResponse = serde_json::from_value(legacy).expect("legacy response remains readable");
        assert!(decoded.output.is_none());
    }
}
