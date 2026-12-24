use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Ui {
    multi: MultiProgress,
    quiet: bool,
    verbose: bool,
}

impl Ui {
    pub fn new(quiet: bool, verbose: bool) -> Self {
        Self {
            multi: MultiProgress::new(),
            quiet,
            verbose,
        }
    }

    pub fn is_visible(&self) -> bool {
        !self.quiet
    }

    pub fn info(&self, message: impl AsRef<str>) {
        if !self.quiet {
            let _ = self.multi.println(format!("[info] {}", message.as_ref()));
        }
    }

    pub fn debug(&self, message: impl AsRef<str>) {
        if self.verbose && !self.quiet {
            let _ = self.multi.println(format!("[debug] {}", message.as_ref()));
        }
    }

    pub fn success(&self, message: impl AsRef<str>) {
        if !self.quiet {
            let _ = self.multi.println(format!("[ok] {}", message.as_ref()));
        }
    }

    pub fn error(&self, message: impl AsRef<str>) {
        let _ = self.multi.println(format!("[error] {}", message.as_ref()));
    }

    pub fn spinner(&self, message: impl Into<String>) -> ProgressBar {
        if self.quiet {
            return ProgressBar::hidden();
        }

        let progress = self.multi.add(ProgressBar::new_spinner());
        if let Ok(style) = ProgressStyle::with_template("{spinner} {msg}") {
            progress.set_style(style.tick_chars("|/-\\ "));
        }
        progress.set_message(message.into());
        progress.enable_steady_tick(Duration::from_millis(100));
        progress
    }

    pub fn progress_bar(&self, total_bytes: u64, message: impl Into<String>) -> ProgressBar {
        if self.quiet {
            return ProgressBar::hidden();
        }

        let progress = self.multi.add(ProgressBar::new(total_bytes));
        if let Ok(style) =
            ProgressStyle::with_template("{msg} [{bar:32}] {bytes}/{total_bytes} {eta}")
        {
            progress.set_style(style.progress_chars("=> "));
        }
        progress.set_message(message.into());
        progress
    }
}
