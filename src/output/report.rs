use crate::utils::ui::Ui;
use serde_json::Value;

#[derive(Debug, Clone, Copy)]
pub enum MessageLevel {
    Info,
    Success,
    Error,
    Debug,
}

#[derive(Debug)]
pub struct ReportMessage {
    pub level: MessageLevel,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct CommandReport {
    pub exit_code: i32,
    pub data: Option<Value>,
    pub messages: Vec<ReportMessage>,
}

impl CommandReport {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn failure(message: impl Into<String>) -> Self {
        let mut report = Self::default();
        report.error(message);
        report
    }

    pub fn info(&mut self, message: impl Into<String>) {
        self.push(MessageLevel::Info, message);
    }

    pub fn success(&mut self, message: impl Into<String>) {
        self.push(MessageLevel::Success, message);
    }

    pub fn error(&mut self, message: impl Into<String>) {
        self.exit_code = 1;
        self.push(MessageLevel::Error, message);
    }

    pub fn debug(&mut self, message: impl Into<String>) {
        self.push(MessageLevel::Debug, message);
    }

    fn push(&mut self, level: MessageLevel, message: impl Into<String>) {
        self.messages.push(ReportMessage {
            level,
            text: message.into(),
        });
    }

    pub fn stdout(&self) -> Vec<String> {
        self.messages
            .iter()
            .filter(|message| !matches!(message.level, MessageLevel::Error))
            .map(|message| message.text.clone())
            .collect()
    }

    pub fn stderr(&self) -> Vec<String> {
        self.messages
            .iter()
            .filter(|message| matches!(message.level, MessageLevel::Error))
            .map(|message| message.text.clone())
            .collect()
    }

    pub fn render_human(&self, ui: &Ui) {
        for message in &self.messages {
            match message.level {
                MessageLevel::Info => ui.info(&message.text),
                MessageLevel::Success => ui.success(&message.text),
                MessageLevel::Error => ui.error(&message.text),
                MessageLevel::Debug => ui.debug(&message.text),
            }
        }
    }
}
