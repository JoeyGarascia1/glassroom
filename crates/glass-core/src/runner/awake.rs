//! Keeps the Mac from falling asleep while a job or a model's download runs. The display may still turn off, and closing
//! the lid still sleeps.
use std::process::{Child, Command, Stdio};

#[derive(Default)]
pub struct KeepAwake(Option<Child>);

impl KeepAwake {
    pub fn set(&mut self, awake: bool) {
        if !awake {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                // Collects the ended process
                let _ = child.wait();
            }
        } else if self.0.is_none() {
            // `-w` ends it with this app, also after a crash
            let started = Command::new("/usr/bin/caffeinate")
                .args(["-i", "-w", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            match started {
                Ok(child) => self.0 = Some(child),
                Err(err) => tracing::warn!("The Mac may fall asleep meanwhile: {err}"),
            }
        }
    }

    #[cfg(test)]
    pub fn process(&self) -> Option<u32> {
        self.0.as_ref().map(Child::id)
    }
}
