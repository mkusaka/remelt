//! Wall-clock deadlines for direct children. Descendants require OS isolation.
use std::{
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        // A completed Child caches its exit status. Killing an already waited
        // child is a no-op, even if another process has since reused the PID.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait(mut child: Guard, deadline: Instant) -> Result<ExitStatus, String> {
    loop {
        if let Some(status) = child.0.try_wait().map_err(|_| "cannot wait for tool")? {
            return Ok(status);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("tool deadline exceeded".into());
        }
        thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

pub fn status(command: &mut Command, seconds: u64) -> Result<ExitStatus, String> {
    let child = Guard(
        command
            .spawn()
            .map_err(|_| "cannot start verification tool")?,
    );
    wait(child, Instant::now() + Duration::from_secs(seconds))
}

pub fn decode(command: &mut Command) -> Result<String, String> {
    decode_with_limit(command, Duration::from_secs(60))
}

fn decode_with_limit(command: &mut Command, limit: Duration) -> Result<String, String> {
    let mut child = Guard(
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "cannot start LLVM tool")?,
    );
    let deadline = Instant::now() + limit;
    let pipe = child.0.stdout.take().ok_or("missing LLVM output")?;
    let (tx, rx) = mpsc::sync_channel(1);
    // Do not block the watchdog while reading a slow or stalled pipe.
    thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(super::bounded(pipe));
        })
        .map_err(|_| "cannot start LLVM reader")?;
    let result = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "LLVM output unavailable before deadline")??;
    if !wait(child, deadline)?.success() {
        return Err("invalid or incompatible LLVM inputs".into());
    }
    Ok(result)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn stalled_output_and_closed_pipe_share_one_deadline() {
        for script in ["exec sleep 30", "exec 1>&-; exec sleep 30"] {
            let start = Instant::now();
            let result = decode_with_limit(
                Command::new("sh").args(["-c", script]),
                Duration::from_millis(100),
            );
            assert!(result.unwrap_err().contains("deadline"));
            assert!(start.elapsed() < Duration::from_secs(10));
        }
    }

    #[test]
    fn reject_failed_tool_even_after_valid_output() {
        let result = decode(Command::new("sh").args(["-c", "echo output; exit 1"]));
        assert_eq!(result.unwrap_err(), "invalid or incompatible LLVM inputs");
    }
}
