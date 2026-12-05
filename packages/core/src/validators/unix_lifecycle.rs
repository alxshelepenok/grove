use super::{ExecutionRequest, ProcessOutput, RunnerFiles};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_secs(1);

struct ProcessState {
    child: Child,
    process_group: i32,
    reaped: bool,
}

impl ProcessState {
    fn spawn(command: &[String], files: &RunnerFiles) -> Result<Self, String> {
        let mut process = Command::new(&command[0]);
        process
            .args(&command[1..])
            .env_clear()
            .stdin(Stdio::from(files.clone_stdin()?))
            .stdout(Stdio::from(files.clone_stdout()?))
            .stderr(Stdio::from(files.clone_stderr()?))
            .process_group(0);
        let child = process
            .spawn()
            .map_err(|error| format!("could not start process: {error}"))?;
        Ok(Self {
            process_group: child.id() as i32,
            child,
            reaped: false,
        })
    }

    fn terminate_and_reap(&mut self) -> Result<ExitStatus, String> {
        let mut status = self
            .child
            .try_wait()
            .map_err(|error| format!("could not inspect validator process: {error}"))?;
        let terminated = unsafe { libc::kill(-self.process_group, libc::SIGKILL) };
        if terminated != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!(
                    "could not terminate validator process group: {error}"
                ));
            }
        }
        let deadline = Instant::now() + GRACE;
        while status.is_none() && Instant::now() < deadline {
            status = self
                .child
                .try_wait()
                .map_err(|error| format!("could not reap validator process: {error}"))?;
            if status.is_none() {
                thread::sleep(Duration::from_millis(2));
            }
        }
        let status = status.ok_or_else(|| "validator process cleanup timed out".to_string())?;
        self.reaped = true;
        Ok(status)
    }
}

impl Drop for ProcessState {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.terminate_and_reap();
        }
    }
}

pub(super) fn execute(request: ExecutionRequest<'_>) -> Result<ProcessOutput, String> {
    let mut files = RunnerFiles::create(request.input)?;
    let mut process = ProcessState::spawn(request.command, &files)?;
    let started = Instant::now();
    let timeout = Duration::from_millis(request.validator.timeout_ms);
    let outcome = loop {
        if started.elapsed() >= timeout {
            break Err("process timed out".to_string());
        }
        if files.stdout_len()? > request.validator.max_stdout_bytes as u64 {
            break Err("stdout exceeded configured byte limit".to_string());
        }
        if files.stderr_len()? > request.validator.max_stderr_bytes as u64 {
            break Err("stderr exceeded configured byte limit".to_string());
        }
        match process
            .child
            .try_wait()
            .map_err(|error| format!("could not inspect validator process: {error}"))?
        {
            Some(_) => break Ok(()),
            None => thread::sleep(Duration::from_millis(2)),
        }
    };
    let status = process.terminate_and_reap()?;
    outcome?;
    if files.stderr_len()? > request.validator.max_stderr_bytes as u64 {
        return Err("stderr exceeded configured byte limit".to_string());
    }
    let stdout = files.read_stdout(request.validator.max_stdout_bytes)?;
    Ok(ProcessOutput { stdout, status })
}
