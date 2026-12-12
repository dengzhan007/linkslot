//! Minimal human/error reporter for the extension binary. Everything goes to
//! stderr; stdout is reserved for machine output.

use std::io::Write;

pub struct Reporter {
    verbose: bool,
}

impl Reporter {
    pub fn new(verbose: bool) -> Reporter {
        Reporter { verbose }
    }

    pub fn verbose(&self) -> bool {
        self.verbose
    }

    pub fn warn(&mut self, message: impl AsRef<str>) {
        let _ = writeln!(
            std::io::stderr(),
            "linksave-ext: 警告：{}",
            message.as_ref()
        );
    }

    pub fn info(&mut self, message: impl AsRef<str>) {
        if self.verbose {
            let _ = writeln!(std::io::stderr(), "linksave-ext: {}", message.as_ref());
        }
    }

    pub fn debug(&mut self, message: impl AsRef<str>) {
        if self.verbose {
            let _ = writeln!(
                std::io::stderr(),
                "linksave-ext: debug: {}",
                message.as_ref()
            );
        }
    }
}
