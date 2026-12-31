use crate::utils::ui::Ui;
use super::contract::CommandOutput;
use serde_json::Value;

#[derive(Debug, Clone, Copy)]
pub enum MessageLevel { Info, Success, Error }

#[derive(Debug)]
pub struct ReportMessage { pub level: MessageLevel, pub text: String }

#[derive(Debug, Default)]
pub struct CommandReport {
    pub exit_code: i32,
    pub data: Option<Value>,
    /// Typed, versioned output for downstream command consumers.
    pub output: Option<CommandOutput>,
    pub messages: Vec<ReportMessage>,
    pub streamed: bool,
}

impl CommandReport {
    pub fn empty() -> Self { Self::default() }
    pub fn failure(message: impl Into<String>) -> Self {
        let mut report = Self::default();
        report.error(message);
        report
    }
    pub fn info(&mut self, message: impl Into<String>) { self.push(MessageLevel::Info, message); }
    pub fn success(&mut self, message: impl Into<String>) { self.push(MessageLevel::Success, message); }
    pub fn error(&mut self, message: impl Into<String>) {
        self.exit_code = 1;
        self.push(MessageLevel::Error, message);
    }
    pub fn mark_streamed(&mut self) { self.streamed = true; }
    fn push(&mut self, level: MessageLevel, message: impl Into<String>) {
        self.messages.push(ReportMessage { level, text: message.into() });
    }
    pub fn stdout(&self) -> Vec<String> {
        self.messages.iter().filter(|message| !matches!(message.level, MessageLevel::Error)).map(|message| message.text.clone()).collect()
    }
    pub fn stderr(&self) -> Vec<String> {
        self.messages.iter().filter(|message| matches!(message.level, MessageLevel::Error)).map(|message| message.text.clone()).collect()
    }
    pub fn render_human(&self, ui: &Ui) {
        if self.streamed { return; }
        for message in &self.messages {
            match message.level {
                MessageLevel::Info => ui.info(&message.text),
                MessageLevel::Success => ui.success(&message.text),
                MessageLevel::Error => ui.error(&message.text),
            }
        }
    }
}
