use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Ui {
    multi: MultiProgress,
    quiet: bool,
}

impl Ui {
    pub fn new(quiet: bool, _verbose: bool) -> Self {
        Self { multi: MultiProgress::new(), quiet }
    }

    pub fn is_visible(&self) -> bool { !self.quiet }

    pub fn info(&self, message: impl AsRef<str>) {
        if !self.quiet { let _ = self.multi.println(format!("[info] {}", message.as_ref())); }
    }

    pub fn success(&self, message: impl AsRef<str>) {
        if !self.quiet { let _ = self.multi.println(format!("[ok] {}", message.as_ref())); }
    }

    pub fn error(&self, message: impl AsRef<str>) {
        let _ = self.multi.println(format!("[error] {}", message.as_ref()));
    }

    pub fn spinner(&self, message: impl Into<String>) -> ProgressBar {
        if self.quiet { return ProgressBar::hidden(); }
        let spinner = self.multi.add(ProgressBar::new_spinner());
        spinner.set_style(ProgressStyle::with_template("{spinner:.cyan} {msg}")
            .unwrap_or_else(|_| ProgressStyle::default_spinner()));
        spinner.set_message(message.into());
        spinner.enable_steady_tick(Duration::from_millis(90));
        spinner
    }

    pub fn tree_entry(&self, message: &str, is_file: bool) {
        if self.quiet { return; }
        let color = if is_file { "\x1b[94m" } else { "\x1b[96m" };
        let _ = self.multi.println(format!("{color}{message}\x1b[0m"));
    }

    pub fn progress_bar(&self, total_bytes: u64, message: impl Into<String>) -> ProgressBar {
        if self.quiet { return ProgressBar::hidden(); }
        let progress = self.multi.add(ProgressBar::new(total_bytes));
        if let Ok(style) = ProgressStyle::with_template("{msg} [{bar:32}] {bytes}/{total_bytes} {eta}") {
            progress.set_style(style.progress_chars("=> "));
        }
        progress.set_message(message.into());
        progress
    }
}
