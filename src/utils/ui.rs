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

    /// Print a standard status message without breaking active spinners/bars
    pub fn info(&self, msg: impl AsRef<str>) {
        if !self.quiet {
            let _ = self.multi.println(format!("ℹ {}", msg.as_ref()));
        }
    }

    /// Print debug/verbose details only when `--verbose` is passed
    pub fn debug(&self, msg: impl AsRef<str>) {
        if self.verbose && !self.quiet {
            let _ = self.multi.println(format!("🔍 {}", msg.as_ref()));
        }
    }

    /// Print a success message
    pub fn success(&self, msg: impl AsRef<str>) {
        if !self.quiet {
            let _ = self.multi.println(format!("✔ {}", msg.as_ref()));
        }
    }

    /// Print an error message (always shown, even in `--quiet` mode)
    pub fn error(&self, msg: impl AsRef<str>) {
        let _ = self.multi.println(format!("✖ {}", msg.as_ref()));
    }

    /// Create an indeterminate spinner for tasks without known byte sizes
    pub fn spinner(&self, msg: impl Into<String>) -> ProgressBar {
        if self.quiet {
            return ProgressBar::hidden();
        }
        let pb = self.multi.add(ProgressBar::new_spinner());
        pb.set_style(
            ProgressStyle::with_template("{spinner:.cyan} {msg}")
                .unwrap()
                .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ "),
        );
        pb.set_message(msg.into());
        pb.enable_steady_tick(Duration::from_millis(80));
        pb
    }

    /// Create a byte-tracking progress bar (ideal for `fs_extra` copy/move)
    pub fn progress_bar(&self, total_bytes: u64, msg: impl Into<String>) -> ProgressBar {
        if self.quiet {
            return ProgressBar::hidden();
        }
        let pb = self.multi.add(ProgressBar::new(total_bytes));
        pb.set_style(
            ProgressStyle::with_template(
                "{spinner:.green} [{elapsed_precise}] [{bar:35.cyan/blue}] {bytes}/{total_bytes} ({eta}) {msg}",
            )
                .unwrap()
                .progress_chars("#>-"),
        );
        pb.set_message(msg.into());
        pb
    }
}
