use crate::checksum::checksum_bytes;
use crate::diagnostic::Diagnostic;
use crate::json_parse::{parse_json, Json};
use crate::projects::{registry_load, registry_name_for_path, registry_path, user_grove_dir};
use crate::transaction::{ManagedCandidate, ValidationContext};
use crate::transaction_paths::NAMES;
use crate::{abspath, execution_context::CommandContext};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const VERSION: i64 = 1;
const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const DEFAULT_STDOUT_BYTES: usize = 262_144;
const DEFAULT_STDERR_BYTES: usize = 65_536;
const DEFAULT_DIAGNOSTIC_BYTES: usize = 16_384;
const MAX_TIMEOUT_MS: u64 = 300_000;
const MAX_OUTPUT_BYTES: usize = 1_048_576;
const MAX_DIAGNOSTIC_BYTES: usize = 65_536;
const MAX_COMMAND_PARTS: usize = 128;
const MAX_COMMAND_PART_BYTES: usize = 32_768;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValidatorFile {
    #[serde(default)]
    validators: Vec<ValidatorConfig>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidatorConfig {
    name: String,
    command: Vec<String>,
    project: Option<String>,
    #[serde(default = "default_timeout_ms")]
    timeout_ms: u64,
    #[serde(default = "default_stdout_bytes")]
    max_stdout_bytes: usize,
    #[serde(default = "default_stderr_bytes")]
    max_stderr_bytes: usize,
    #[serde(default = "default_diagnostic_bytes")]
    max_diagnostic_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct ValidatorSet {
    validators: Vec<LoadedValidator>,
}

#[derive(Clone, Debug)]
struct LoadedValidator {
    config: ValidatorConfig,
    config_dir: PathBuf,
}

trait ProcessAdapter {
    fn execute(&self, request: ExecutionRequest<'_>) -> Result<ProcessOutput, String>;
}

struct NativeProcessAdapter;

struct ExecutionRequest<'a> {
    validator: &'a ValidatorConfig,
    command: &'a [String],
    input: &'a [u8],
}

struct ProcessOutput {
    stdout: Vec<u8>,
    status: std::process::ExitStatus,
}

#[derive(Clone, Debug)]
pub(crate) struct ValidatorResult {
    pub(crate) name: String,
    pub(crate) status: ValidatorStatus,
    pub(crate) details: Vec<ValidatorFinding>,
}

#[derive(Clone, Debug)]
pub(crate) struct ValidatorFinding {
    pub(crate) issue: String,
    pub(crate) details: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValidatorStatus {
    Allow,
    Deny,
    Error,
}

pub(crate) struct CandidateValidatorFailure {
    pub(crate) diagnostic: Diagnostic,
    pub(crate) results: Vec<ValidatorResult>,
}

#[derive(Clone, Debug)]
pub(crate) struct ValidationReport {
    pub(crate) results: Vec<ValidatorResult>,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

struct RunnerFiles {
    directory: PathBuf,
    stdin: Option<std::fs::File>,
    stdout: Option<std::fs::File>,
    stderr: Option<std::fs::File>,
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

fn default_stdout_bytes() -> usize {
    DEFAULT_STDOUT_BYTES
}

fn default_stderr_bytes() -> usize {
    DEFAULT_STDERR_BYTES
}

fn default_diagnostic_bytes() -> usize {
    DEFAULT_DIAGNOSTIC_BYTES
}

fn config_error(reason: impl Into<String>) -> Diagnostic {
    Diagnostic::system_error_details(
        "external validator configuration is invalid",
        vec![("reason".to_string(), reason.into())],
    )
}

fn runner_error(name: &str, reason: impl Into<String>) -> Diagnostic {
    Diagnostic::system_error_details(
        "external validator execution failed",
        vec![
            ("validator".to_string(), name.to_string()),
            ("reason".to_string(), reason.into()),
        ],
    )
}

fn validate_config(config: &ValidatorConfig) -> Result<(), Diagnostic> {
    if config.name.is_empty()
        || config.name.len() > 128
        || config.name.chars().any(|value| value.is_control())
    {
        return Err(config_error("validator name is invalid"));
    }
    if config.command.is_empty() || config.command.len() > MAX_COMMAND_PARTS {
        return Err(config_error(format!(
            "validator '{}' command must contain 1 to {MAX_COMMAND_PARTS} strings",
            config.name
        )));
    }
    if config
        .project
        .as_ref()
        .is_some_and(|project| project.trim().is_empty())
    {
        return Err(config_error(format!(
            "validator '{}' project must be nonblank",
            config.name
        )));
    }
    if config
        .command
        .iter()
        .any(|part| part.is_empty() || part.len() > MAX_COMMAND_PART_BYTES || part.contains('\0'))
    {
        return Err(config_error(format!(
            "validator '{}' command contains an invalid string",
            config.name
        )));
    }
    if !(1..=MAX_TIMEOUT_MS).contains(&config.timeout_ms) {
        return Err(config_error(format!(
            "validator '{}' timeout_ms is outside 1..={MAX_TIMEOUT_MS}",
            config.name
        )));
    }
    for (field, value) in [
        ("max_stdout_bytes", config.max_stdout_bytes),
        ("max_stderr_bytes", config.max_stderr_bytes),
    ] {
        if !(1..=MAX_OUTPUT_BYTES).contains(&value) {
            return Err(config_error(format!(
                "validator '{}' {field} is outside 1..={MAX_OUTPUT_BYTES}",
                config.name
            )));
        }
    }
    if !(1..=MAX_DIAGNOSTIC_BYTES).contains(&config.max_diagnostic_bytes) {
        return Err(config_error(format!(
            "validator '{}' max_diagnostic_bytes is outside 1..={MAX_DIAGNOSTIC_BYTES}",
            config.name
        )));
    }
    Ok(())
}

pub fn load_validator_set() -> Result<ValidatorSet, Diagnostic> {
    load_validator_set_for_root(None)
}

fn load_validator_set_for_root(root: Option<&str>) -> Result<ValidatorSet, Diagnostic> {
    let grove_dir = user_grove_dir();
    let project = root.and_then(registered_project_name);
    let mut validators = Vec::new();
    load_validator_file(
        &grove_dir.join("validators.toml"),
        project.as_deref(),
        &mut validators,
    )?;
    for path in validator_fragment_paths(&grove_dir.join("validators.d"))? {
        load_validator_file(&path, project.as_deref(), &mut validators)?;
    }
    reject_active_duplicates(&validators)?;
    Ok(ValidatorSet { validators })
}

fn registered_project_name(root: &str) -> Option<String> {
    let registry = registry_load(&registry_path())?;
    registry_name_for_path(&registry, &abspath(root))
}

fn validator_fragment_paths(directory: &Path) -> Result<Vec<PathBuf>, Diagnostic> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(config_error(format!(
                "could not read validators.d: {error}"
            )))
        }
    };
    let mut paths = entries
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| config_error(format!("could not read validators.d: {error}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "toml")
            && std::fs::metadata(path)
                .map(|metadata| metadata.is_file())
                .unwrap_or(true)
    });
    paths.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    Ok(paths)
}

fn load_validator_file(
    path: &Path,
    project: Option<&str>,
    output: &mut Vec<LoadedValidator>,
) -> Result<(), Diagnostic> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(config_error(format!("could not inspect config: {error}"))),
        Ok(_) => {}
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|error| config_error(format!("could not canonicalize config: {error}")))?;
    let bytes = std::fs::read(&canonical)
        .map_err(|error| config_error(format!("could not read config: {error}")))?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| config_error("config is not valid UTF-8"))?;
    if text.trim().is_empty() {
        return Ok(());
    }
    let validators = parse_validator_file(text)?;
    let config_dir = canonical_config_dir(&canonical);
    output.extend(
        validators
            .into_iter()
            .filter(|validator| {
                validator
                    .project
                    .as_deref()
                    .is_none_or(|name| Some(name) == project)
            })
            .map(|config| LoadedValidator {
                config,
                config_dir: config_dir.clone(),
            }),
    );
    Ok(())
}

fn reject_active_duplicates(validators: &[LoadedValidator]) -> Result<(), Diagnostic> {
    let mut names = BTreeSet::new();
    for validator in validators {
        if !names.insert(&validator.config.name) {
            return Err(config_error(format!(
                "duplicate validator name '{}'",
                validator.config.name
            )));
        }
    }
    Ok(())
}

fn canonical_config_dir(canonical: &Path) -> PathBuf {
    let directory = canonical.parent().unwrap_or_else(|| Path::new("."));
    platform_config_dir(directory)
}

#[cfg(not(windows))]
fn platform_config_dir(directory: &Path) -> PathBuf {
    directory.to_path_buf()
}

#[cfg(windows)]
fn platform_config_dir(directory: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    const VERBATIM_PREFIX: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    const UNC_PREFIX: &[u16] = &[
        b'\\' as u16,
        b'\\' as u16,
        b'?' as u16,
        b'\\' as u16,
        b'U' as u16,
        b'N' as u16,
        b'C' as u16,
        b'\\' as u16,
    ];

    let path = directory.as_os_str().encode_wide().collect::<Vec<_>>();
    let normalized = if let Some(remainder) = path.strip_prefix(UNC_PREFIX) {
        [b'\\' as u16, b'\\' as u16]
            .into_iter()
            .chain(remainder.iter().copied())
            .collect()
    } else if let Some(remainder) = path.strip_prefix(VERBATIM_PREFIX) {
        remainder.to_vec()
    } else {
        path
    };
    PathBuf::from(OsString::from_wide(&normalized))
}

fn parse_validator_file(text: &str) -> Result<Vec<ValidatorConfig>, Diagnostic> {
    let document = text
        .parse::<toml_edit::Document>()
        .map_err(|error| config_error(format!("malformed TOML: {error}")))?;
    if let Some((key, item)) = document.as_table().get_key_value("validators") {
        if key.display_repr() != "validators" || !item.is_array_of_tables() {
            return Err(config_error(
                "validators must use literal [[validators]] array-of-table entries",
            ));
        }
    }
    let file: ValidatorFile =
        toml::from_str(text).map_err(|error| config_error(format!("malformed TOML: {error}")))?;
    for validator in &file.validators {
        validate_config(validator)?;
    }
    Ok(file.validators)
}

pub(crate) fn validate_candidate(
    context: &ValidationContext<'_>,
) -> Result<(), CandidateValidatorFailure> {
    let set = load_validator_set_for_root(Some(context.intent().root())).map_err(|diagnostic| {
        CandidateValidatorFailure {
            diagnostic,
            results: Vec::new(),
        }
    })?;
    let request = candidate_request(context);
    let mut results = Vec::with_capacity(set.validators.len());
    for loaded in &set.validators {
        let validator = &loaded.config;
        let command = resolve_command(validator, &loaded.config_dir);
        let outcome = NativeProcessAdapter
            .execute(ExecutionRequest {
                validator,
                command: &command,
                input: request.as_bytes(),
            })
            .map_err(|reason| runner_error(&validator.name, reason))
            .and_then(|output| validate_output(validator, output));
        match outcome {
            Ok(ValidatorDecision::Allow) => results.push(ValidatorResult {
                name: validator.name.clone(),
                status: ValidatorStatus::Allow,
                details: Vec::new(),
            }),
            Ok(ValidatorDecision::Deny(findings)) => {
                results.push(ValidatorResult {
                    name: validator.name.clone(),
                    status: ValidatorStatus::Deny,
                    details: findings,
                });
                return Err(CandidateValidatorFailure {
                    diagnostic: Diagnostic::invariant_error("external validator denied candidate"),
                    results,
                });
            }
            Err(diagnostic) => {
                results.push(ValidatorResult {
                    name: validator.name.clone(),
                    status: ValidatorStatus::Error,
                    details: Vec::new(),
                });
                return Err(CandidateValidatorFailure {
                    diagnostic,
                    results,
                });
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_current_state(
    ctx: &impl CommandContext,
    current: &ManagedCandidate,
) -> Result<ValidationReport, Diagnostic> {
    crate::session_lock::ensure_shared_ownership(ctx)?;
    let set = load_validator_set_for_root(Some(ctx.root()))?;
    let request = full_state_request(ctx, current);
    crate::session_lock::ensure_shared_ownership(ctx)?;
    let mut results = Vec::with_capacity(set.validators.len());
    let mut diagnostics = Vec::new();

    for loaded in &set.validators {
        let validator = &loaded.config;
        crate::session_lock::ensure_shared_ownership(ctx)?;
        let command = resolve_command(validator, &loaded.config_dir);
        let outcome = NativeProcessAdapter
            .execute(ExecutionRequest {
                validator,
                command: &command,
                input: request.as_bytes(),
            })
            .map_err(|reason| runner_error(&validator.name, reason))
            .and_then(|output| validate_output(validator, output));
        crate::session_lock::ensure_shared_ownership(ctx)?;

        match outcome {
            Ok(ValidatorDecision::Allow) => results.push(ValidatorResult {
                name: validator.name.clone(),
                status: ValidatorStatus::Allow,
                details: Vec::new(),
            }),
            Ok(ValidatorDecision::Deny(findings)) => results.push(ValidatorResult {
                name: validator.name.clone(),
                status: ValidatorStatus::Deny,
                details: findings,
            }),
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                results.push(ValidatorResult {
                    name: validator.name.clone(),
                    status: ValidatorStatus::Error,
                    details: Vec::new(),
                });
            }
        }
    }

    Ok(ValidationReport {
        results,
        diagnostics,
    })
}

fn resolve_command(validator: &ValidatorConfig, config_dir: &Path) -> Vec<String> {
    let directory = config_dir.to_string_lossy();
    validator
        .command
        .iter()
        .map(|part| part.replace("${config_dir}", &directory))
        .collect()
}

#[cfg(unix)]
mod unix_lifecycle;

#[cfg(windows)]
mod windows_lifecycle {
    use super::{ExecutionRequest, ProcessOutput, RunnerFiles};
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
        InitializeProcThreadAttributeList, ResumeThread, UpdateProcThreadAttribute,
        WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
        EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        STARTF_USESTDHANDLES, STARTUPINFOEXW,
    };

    trait WindowsApi: Sync {
        fn create_job(&self) -> Result<HANDLE, String>;
        fn configure_job(&self, job: HANDLE) -> Result<(), String>;
        fn create_process(
            &self,
            launch: &mut ProcessLaunch<'_>,
        ) -> Result<PROCESS_INFORMATION, String>;
        fn assign(&self, job: HANDLE, process: HANDLE) -> Result<(), String>;
        fn resume(&self, thread: HANDLE) -> Result<(), String>;
        fn terminate_job(&self, job: HANDLE) -> Result<(), String>;
        fn terminate_process(&self, process: HANDLE) -> Result<(), String>;
        fn wait(&self, process: HANDLE, milliseconds: u32) -> Result<u32, String>;
        fn exit_code(&self, process: HANDLE) -> Result<u32, String>;
        fn close(&self, handle: HANDLE);
    }

    struct ProcessLaunch<'a> {
        application: &'a [u16],
        command_line: &'a mut [u16],
        environment: &'a [u16],
        startup: &'a STARTUPINFOEXW,
    }

    struct NativeWindowsApi;

    static NATIVE_WINDOWS_API: NativeWindowsApi = NativeWindowsApi;

    impl WindowsApi for NativeWindowsApi {
        fn create_job(&self) -> Result<HANDLE, String> {
            let handle = unsafe { CreateJobObjectW(null(), null()) };
            if handle.is_null() {
                Err(last_error("could not create process job"))
            } else {
                Ok(handle)
            }
        }

        fn configure_job(&self, job: HANDLE) -> Result<(), String> {
            let mut information: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
            information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&information as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            } == 0
            {
                Err(last_error("could not configure process job"))
            } else {
                Ok(())
            }
        }

        fn create_process(
            &self,
            launch: &mut ProcessLaunch<'_>,
        ) -> Result<PROCESS_INFORMATION, String> {
            let mut information: PROCESS_INFORMATION = unsafe { zeroed() };
            if unsafe {
                CreateProcessW(
                    launch.application.as_ptr(),
                    launch.command_line.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                    launch.environment.as_ptr().cast(),
                    null(),
                    &launch.startup.StartupInfo,
                    &mut information,
                )
            } == 0
            {
                Err(last_error("could not start process"))
            } else {
                Ok(information)
            }
        }

        fn assign(&self, job: HANDLE, process: HANDLE) -> Result<(), String> {
            if unsafe { AssignProcessToJobObject(job, process) } == 0 {
                Err(last_error("could not assign process job"))
            } else {
                Ok(())
            }
        }

        fn resume(&self, thread: HANDLE) -> Result<(), String> {
            if unsafe { ResumeThread(thread) } == u32::MAX {
                Err(last_error("could not resume suspended validator thread"))
            } else {
                Ok(())
            }
        }

        fn terminate_job(&self, job: HANDLE) -> Result<(), String> {
            if unsafe { TerminateJobObject(job, 1) } == 0 {
                Err(last_error("could not terminate validator job"))
            } else {
                Ok(())
            }
        }

        fn terminate_process(&self, process: HANDLE) -> Result<(), String> {
            if unsafe { windows_sys::Win32::System::Threading::TerminateProcess(process, 1) } == 0 {
                Err(last_error("could not terminate validator process"))
            } else {
                Ok(())
            }
        }

        fn wait(&self, process: HANDLE, milliseconds: u32) -> Result<u32, String> {
            let result = unsafe { WaitForSingleObject(process, milliseconds) };
            if result == WAIT_OBJECT_0 || result == WAIT_TIMEOUT {
                Ok(result)
            } else {
                Err(last_error("could not wait for validator process"))
            }
        }

        fn exit_code(&self, process: HANDLE) -> Result<u32, String> {
            let mut exit_code = 0;
            if unsafe { GetExitCodeProcess(process, &mut exit_code) } == 0 {
                Err(last_error("could not read process exit status"))
            } else {
                Ok(exit_code)
            }
        }

        fn close(&self, handle: HANDLE) {
            unsafe {
                CloseHandle(handle);
            }
        }
    }

    struct OwnedHandle {
        handle: HANDLE,
        api: &'static dyn WindowsApi,
    }

    impl OwnedHandle {
        fn new(handle: HANDLE, operation: &str) -> Result<Self, String> {
            if handle.is_null() {
                Err(last_error(operation))
            } else {
                Ok(Self {
                    handle,
                    api: &NATIVE_WINDOWS_API,
                })
            }
        }

        fn raw(&self) -> HANDLE {
            self.handle
        }

        fn created(handle: HANDLE, api: &'static dyn WindowsApi) -> Self {
            Self { handle, api }
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                self.api.close(self.handle);
            }
        }
    }

    struct AttributeList {
        storage: Vec<usize>,
        pointer: *mut c_void,
    }

    impl AttributeList {
        fn handles(handles: &[HANDLE]) -> Result<Self, String> {
            let mut bytes = 0;
            unsafe {
                InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
            }
            let words = bytes.div_ceil(size_of::<usize>());
            let mut storage = vec![0usize; words];
            let pointer = storage.as_mut_ptr().cast();
            if unsafe { InitializeProcThreadAttributeList(pointer, 1, 0, &mut bytes) } == 0 {
                return Err(last_error("could not initialize process attribute list"));
            }
            if unsafe {
                UpdateProcThreadAttribute(
                    pointer,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    std::mem::size_of_val(handles),
                    null_mut(),
                    null(),
                )
            } == 0
            {
                unsafe {
                    DeleteProcThreadAttributeList(pointer);
                }
                return Err(last_error("could not restrict inherited process handles"));
            }
            Ok(Self { storage, pointer })
        }
    }

    impl Drop for AttributeList {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.pointer);
            }
            self.storage.clear();
        }
    }

    struct ProcessState {
        thread: OwnedHandle,
        process: OwnedHandle,
        job: OwnedHandle,
        api: &'static dyn WindowsApi,
        is_assigned_to_job: bool,
        reaped: bool,
    }

    impl ProcessState {
        fn terminate_and_reap(&mut self) -> Result<(), String> {
            if self.reaped {
                return Ok(());
            }
            match self.api.wait(self.process.raw(), 0)? {
                WAIT_OBJECT_0 => {
                    self.reaped = true;
                    return Ok(());
                }
                WAIT_TIMEOUT => {}
                _ => return Err("unexpected process wait result during cleanup".to_string()),
            }
            let job_terminated =
                self.is_assigned_to_job && self.api.terminate_job(self.job.raw()).is_ok();
            let process_terminated = self.api.terminate_process(self.process.raw()).is_ok();
            match self.api.wait(self.process.raw(), 1_000) {
                Err(error) => Err(format!(
                    "validator process cleanup wait failed after job_assigned={}, job_terminated={job_terminated}, process_terminated={process_terminated}: {error}",
                    self.is_assigned_to_job
                )),
                Ok(WAIT_OBJECT_0) => {
                    self.reaped = true;
                    Ok(())
                }
                Ok(WAIT_TIMEOUT) => Err(format!(
                    "validator process cleanup timed out with job_assigned={}, job_terminated={job_terminated}, process_terminated={process_terminated}",
                    self.is_assigned_to_job
                )),
                Ok(_) => Err("unexpected process wait result during cleanup".to_string()),
            }
        }
    }

    impl Drop for ProcessState {
        fn drop(&mut self) {
            if !self.reaped && self.terminate_and_reap().is_err() {
                self.api.close(self.thread.handle);
                self.api.close(self.process.handle);
                self.api.close(self.job.handle);
                self.thread.handle = null_mut();
                self.process.handle = null_mut();
                self.job.handle = null_mut();
            }
        }
    }

    fn last_error(operation: &str) -> String {
        format!("{operation}: {}", std::io::Error::last_os_error())
    }

    fn wide(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        value.as_ref().encode_wide().chain(Some(0)).collect()
    }

    fn quote_argument(value: &str) -> String {
        if !value.is_empty()
            && !value
                .chars()
                .any(|character| character == ' ' || character == '\t' || character == '"')
        {
            return value.to_string();
        }
        let mut output = String::from("\"");
        let mut backslashes = 0;
        for character in value.chars() {
            if character == '\\' {
                backslashes += 1;
            } else if character == '"' {
                output.push_str(&"\\".repeat(backslashes * 2 + 1));
                output.push('"');
                backslashes = 0;
            } else {
                output.push_str(&"\\".repeat(backslashes));
                output.push(character);
                backslashes = 0;
            }
        }
        output.push_str(&"\\".repeat(backslashes * 2));
        output.push('"');
        output
    }

    fn command_line(command: &[String]) -> Vec<u16> {
        wide(
            command
                .iter()
                .map(|part| quote_argument(part))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    fn environment() -> Vec<u16> {
        let mut block = Vec::new();
        if let Some(root) = std::env::var_os("SYSTEMROOT") {
            block.extend(wide(format!("SystemRoot={}", root.to_string_lossy())));
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        block
    }

    fn duplicate_file(file: &std::fs::File) -> Result<OwnedHandle, String> {
        let current = unsafe { GetCurrentProcess() };
        let mut duplicate = null_mut();
        let success = unsafe {
            DuplicateHandle(
                current,
                file.as_raw_handle(),
                current,
                &mut duplicate,
                0,
                1,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if success == 0 {
            Err(last_error("could not duplicate inherited validator handle"))
        } else {
            OwnedHandle::new(duplicate, "could not duplicate inherited validator handle")
        }
    }

    fn create_job(api: &'static dyn WindowsApi) -> Result<OwnedHandle, String> {
        let job = OwnedHandle::created(api.create_job()?, api);
        api.configure_job(job.raw())?;
        Ok(job)
    }

    fn create_process(
        command: &[String],
        files: &RunnerFiles,
        job: OwnedHandle,
        api: &'static dyn WindowsApi,
    ) -> Result<ProcessState, String> {
        let stdin = duplicate_file(files.stdin_file()?)?;
        let stdout = duplicate_file(files.stdout_file()?)?;
        let stderr = duplicate_file(files.stderr_file()?)?;
        let inherited = [stdin.raw(), stdout.raw(), stderr.raw()];
        let attributes = AttributeList::handles(&inherited)?;
        let mut startup: STARTUPINFOEXW = unsafe { zeroed() };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = stdin.raw();
        startup.StartupInfo.hStdOutput = stdout.raw();
        startup.StartupInfo.hStdError = stderr.raw();
        startup.lpAttributeList = attributes.pointer;
        let application = wide(Path::new(&command[0]));
        let mut line = command_line(command);
        let environment = environment();
        let mut launch = ProcessLaunch {
            application: &application,
            command_line: &mut line,
            environment: &environment,
            startup: &startup,
        };
        let information = api.create_process(&mut launch)?;
        let mut state = ProcessState {
            thread: OwnedHandle::created(information.hThread, api),
            process: OwnedHandle::created(information.hProcess, api),
            job,
            api,
            is_assigned_to_job: false,
            reaped: false,
        };
        if let Err(failure) = api.assign(state.job.raw(), state.process.raw()) {
            return Err(state.terminate_and_reap().err().unwrap_or(failure));
        }
        state.is_assigned_to_job = true;
        if let Err(failure) = api.resume(state.thread.raw()) {
            return Err(state.terminate_and_reap().err().unwrap_or(failure));
        }
        Ok(state)
    }

    pub(super) fn execute(request: ExecutionRequest<'_>) -> Result<ProcessOutput, String> {
        use std::os::windows::process::ExitStatusExt;
        let mut files = RunnerFiles::create(request.input)?;
        let api = &NATIVE_WINDOWS_API;
        let job = create_job(api)?;
        let mut process = create_process(request.command, &files, job, api)?;
        let started = std::time::Instant::now();
        let timeout = std::time::Duration::from_millis(request.validator.timeout_ms);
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
            match api.wait(process.process.raw(), 2)? {
                WAIT_OBJECT_0 => break Ok(()),
                WAIT_TIMEOUT => {}
                _ => break Err("unexpected process wait result".to_string()),
            }
        };
        let cleanup = process.terminate_and_reap();
        outcome?;
        cleanup?;
        if files.stderr_len()? > request.validator.max_stderr_bytes as u64 {
            return Err("stderr exceeded configured byte limit".to_string());
        }
        let exit_code = api.exit_code(process.process.raw())?;
        let stdout = files.read_stdout(request.validator.max_stdout_bytes)?;
        Ok(ProcessOutput {
            stdout,
            status: std::process::ExitStatus::from_raw(exit_code),
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::collections::VecDeque;
        use std::sync::Mutex;

        struct MockWindowsApi {
            failure: Option<&'static str>,
            waits: Mutex<VecDeque<Result<u32, String>>>,
            events: Mutex<Vec<&'static str>>,
        }

        impl MockWindowsApi {
            fn new(
                failure: Option<&'static str>,
                waits: Vec<Result<u32, String>>,
            ) -> &'static Self {
                Box::leak(Box::new(Self {
                    failure,
                    waits: Mutex::new(waits.into()),
                    events: Mutex::new(Vec::new()),
                }))
            }

            fn operation(&self, name: &'static str) -> Result<(), String> {
                self.events.lock().unwrap().push(name);
                if self
                    .failure
                    .is_some_and(|failures| failures.split('+').any(|failure| failure == name))
                {
                    Err(format!("{name} failed"))
                } else {
                    Ok(())
                }
            }
        }

        impl WindowsApi for MockWindowsApi {
            fn create_job(&self) -> Result<HANDLE, String> {
                self.operation("create_job")?;
                Ok(1usize as HANDLE)
            }

            fn configure_job(&self, _: HANDLE) -> Result<(), String> {
                self.operation("configure_job")
            }

            fn create_process(
                &self,
                _: &mut ProcessLaunch<'_>,
            ) -> Result<PROCESS_INFORMATION, String> {
                self.operation("create_process")?;
                let mut information: PROCESS_INFORMATION = unsafe { zeroed() };
                information.hProcess = 2usize as HANDLE;
                information.hThread = 3usize as HANDLE;
                Ok(information)
            }

            fn assign(&self, _: HANDLE, _: HANDLE) -> Result<(), String> {
                self.operation("assign")
            }

            fn resume(&self, _: HANDLE) -> Result<(), String> {
                self.operation("resume")
            }

            fn terminate_job(&self, _: HANDLE) -> Result<(), String> {
                self.operation("terminate_job")
            }

            fn terminate_process(&self, _: HANDLE) -> Result<(), String> {
                self.operation("terminate_process")
            }

            fn wait(&self, _: HANDLE, _: u32) -> Result<u32, String> {
                self.events.lock().unwrap().push("wait");
                self.waits
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or(Ok(WAIT_OBJECT_0))
            }

            fn exit_code(&self, _: HANDLE) -> Result<u32, String> {
                self.operation("exit_code")?;
                Ok(0)
            }

            fn close(&self, handle: HANDLE) {
                match handle as usize {
                    1 => self.events.lock().unwrap().push("close_job"),
                    2 => self.events.lock().unwrap().push("close_process"),
                    3 => self.events.lock().unwrap().push("close_thread"),
                    _ => self.events.lock().unwrap().push("close_other"),
                }
            }
        }

        fn mock_process(api: &'static MockWindowsApi) -> Result<ProcessState, String> {
            let files = RunnerFiles::create(b"request")?;
            let job = create_job(api)?;
            create_process(&["fixture.exe".to_string()], &files, job, api)
        }

        #[test]
        fn windows_command_line_quoting_covers_spaces_quotes_and_backslashes() {
            assert_eq!(quote_argument("plain"), "plain");
            assert_eq!(quote_argument(""), "\"\"");
            assert_eq!(quote_argument("two words"), "\"two words\"");
            assert_eq!(quote_argument("a\"b"), "\"a\\\"b\"");
            assert_eq!(quote_argument(r#"a\"#), r#"a\"#);
            assert_eq!(
                String::from_utf16_lossy(&command_line(&[
                    "C:\\path with space\\tool.exe".to_string(),
                    r#"a\"b\\"#.to_string(),
                ]))
                .trim_end_matches('\0'),
                r#""C:\path with space\tool.exe" "a\\\"b\\\\""#,
            );
        }

        #[test]
        fn win32_injection_covers_job_and_process_creation_failures() {
            for failure in ["create_job", "configure_job", "create_process"] {
                let api = MockWindowsApi::new(Some(failure), Vec::new());
                assert!(mock_process(api).err().unwrap().contains("failed"));
            }
        }

        #[test]
        fn win32_injection_covers_assignment_and_resume_cleanup_order() {
            for failure in ["assign", "resume"] {
                let api =
                    MockWindowsApi::new(Some(failure), vec![Ok(WAIT_TIMEOUT), Ok(WAIT_OBJECT_0)]);
                assert!(mock_process(api).err().unwrap().contains("failed"));
                let events = api.events.lock().unwrap().clone();
                assert!(events.contains(&"assign"));
                assert!(events.contains(&"wait"));
                assert!(events.ends_with(&["close_thread", "close_process", "close_job"]));
            }
        }

        #[test]
        fn win32_injection_covers_termination_failures() {
            let job_failure = MockWindowsApi::new(
                Some("terminate_job"),
                vec![Ok(WAIT_TIMEOUT), Ok(WAIT_OBJECT_0)],
            );
            let mut process = mock_process(job_failure).unwrap();
            assert!(process.terminate_and_reap().is_ok());
            drop(process);
            assert!(job_failure
                .events
                .lock()
                .unwrap()
                .contains(&"terminate_process"));

            let process_failure = MockWindowsApi::new(
                Some("terminate_process"),
                vec![Ok(WAIT_TIMEOUT), Ok(WAIT_OBJECT_0)],
            );
            let mut process = mock_process(process_failure).unwrap();
            assert!(process.terminate_and_reap().is_ok());

            let both_failure = MockWindowsApi::new(
                Some("terminate_job+terminate_process"),
                vec![Ok(WAIT_TIMEOUT), Ok(WAIT_TIMEOUT)],
            );
            let mut process = mock_process(both_failure).unwrap();
            assert!(process.terminate_and_reap().is_err());
        }

        #[test]
        fn win32_injection_covers_wait_timeout_failure_and_already_exited() {
            let timeout = MockWindowsApi::new(None, vec![Ok(WAIT_TIMEOUT), Ok(WAIT_TIMEOUT)]);
            let mut process = mock_process(timeout).unwrap();
            assert!(process
                .terminate_and_reap()
                .unwrap_err()
                .contains("timed out"));

            let failure = MockWindowsApi::new(None, vec![Err("wait failed".to_string())]);
            let mut process = mock_process(failure).unwrap();
            assert_eq!(process.terminate_and_reap().unwrap_err(), "wait failed");

            let exited = MockWindowsApi::new(None, vec![Ok(WAIT_OBJECT_0)]);
            let mut process = mock_process(exited).unwrap();
            assert!(process.terminate_and_reap().is_ok());
            let events = exited.events.lock().unwrap();
            assert!(!events.contains(&"terminate_job"));
            assert!(!events.contains(&"terminate_process"));
        }

        #[test]
        fn win32_injection_covers_exit_code_failure() {
            let api = MockWindowsApi::new(Some("exit_code"), Vec::new());
            assert_eq!(
                api.exit_code(2usize as HANDLE).unwrap_err(),
                "exit_code failed"
            );
        }

        #[test]
        fn win32_unassigned_child_requires_direct_reap_proof() {
            let timeout = MockWindowsApi::new(
                Some("assign+terminate_process"),
                vec![Ok(WAIT_TIMEOUT), Ok(WAIT_TIMEOUT), Ok(WAIT_TIMEOUT)],
            );
            let error = mock_process(timeout).err().unwrap();
            assert!(error.contains("job_assigned=false"));
            assert!(error.contains("process_terminated=false"));
            assert!(!timeout.events.lock().unwrap().contains(&"terminate_job"));

            let wait_failure = MockWindowsApi::new(
                Some("assign+terminate_process"),
                vec![
                    Ok(WAIT_TIMEOUT),
                    Err("nested job wait failed".to_string()),
                    Ok(WAIT_TIMEOUT),
                    Err("nested job wait failed".to_string()),
                ],
            );
            let error = mock_process(wait_failure).err().unwrap();
            assert!(error.contains("job_assigned=false"));
            assert!(error.contains("nested job wait failed"));
            assert!(!wait_failure
                .events
                .lock()
                .unwrap()
                .contains(&"terminate_job"));

            let exited = MockWindowsApi::new(Some("assign"), vec![Ok(WAIT_OBJECT_0)]);
            assert!(mock_process(exited)
                .err()
                .unwrap()
                .contains("assign failed"));
            let events = exited.events.lock().unwrap();
            assert!(!events.contains(&"terminate_job"));
            assert!(!events.contains(&"terminate_process"));
        }
    }
}

impl RunnerFiles {
    fn create(request: &[u8]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "grove-validator-run-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir(&directory)
            .map_err(|error| format!("could not create runner storage: {error}"))?;
        let result = (|| {
            let mut stdin = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(directory.join("stdin"))
                .map_err(|error| format!("could not create validator stdin: {error}"))?;
            stdin
                .write_all(request)
                .map_err(|error| format!("could not stage validator stdin: {error}"))?;
            stdin
                .seek(SeekFrom::Start(0))
                .map_err(|error| format!("could not rewind validator stdin: {error}"))?;
            let stdout = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(directory.join("stdout"))
                .map_err(|error| format!("could not create validator stdout: {error}"))?;
            let stderr = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(directory.join("stderr"))
                .map_err(|error| format!("could not create validator stderr: {error}"))?;
            Ok(Self {
                directory: directory.clone(),
                stdin: Some(stdin),
                stdout: Some(stdout),
                stderr: Some(stderr),
            })
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(directory);
        }
        result
    }

    fn stdout_len(&self) -> Result<u64, String> {
        self.stdout
            .as_ref()
            .ok_or_else(|| "validator stdout is closed".to_string())?
            .metadata()
            .map(|metadata| metadata.len())
            .map_err(|error| format!("could not inspect validator stdout: {error}"))
    }

    #[cfg(windows)]
    fn stdin_file(&self) -> Result<&std::fs::File, String> {
        self.stdin
            .as_ref()
            .ok_or_else(|| "validator stdin is closed".to_string())
    }

    #[cfg(windows)]
    fn stdout_file(&self) -> Result<&std::fs::File, String> {
        self.stdout
            .as_ref()
            .ok_or_else(|| "validator stdout is closed".to_string())
    }

    #[cfg(windows)]
    fn stderr_file(&self) -> Result<&std::fs::File, String> {
        self.stderr
            .as_ref()
            .ok_or_else(|| "validator stderr is closed".to_string())
    }

    #[cfg(unix)]
    fn clone_stdin(&self) -> Result<std::fs::File, String> {
        self.stdin
            .as_ref()
            .ok_or_else(|| "validator stdin is closed".to_string())?
            .try_clone()
            .map_err(|error| format!("could not clone validator stdin: {error}"))
    }

    #[cfg(unix)]
    fn clone_stdout(&self) -> Result<std::fs::File, String> {
        self.stdout
            .as_ref()
            .ok_or_else(|| "validator stdout is closed".to_string())?
            .try_clone()
            .map_err(|error| format!("could not clone validator stdout: {error}"))
    }

    #[cfg(unix)]
    fn clone_stderr(&self) -> Result<std::fs::File, String> {
        self.stderr
            .as_ref()
            .ok_or_else(|| "validator stderr is closed".to_string())?
            .try_clone()
            .map_err(|error| format!("could not clone validator stderr: {error}"))
    }

    fn stderr_len(&self) -> Result<u64, String> {
        self.stderr
            .as_ref()
            .ok_or_else(|| "validator stderr is closed".to_string())?
            .metadata()
            .map(|metadata| metadata.len())
            .map_err(|error| format!("could not inspect validator stderr: {error}"))
    }

    fn read_stdout(&mut self, limit: usize) -> Result<Vec<u8>, String> {
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| "validator stdout is closed".to_string())?;
        stdout
            .seek(SeekFrom::Start(0))
            .map_err(|error| format!("could not rewind validator stdout: {error}"))?;
        let mut bytes = Vec::new();
        stdout
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("could not read validator stdout: {error}"))?;
        if bytes.len() > limit {
            Err("stdout exceeded configured byte limit".to_string())
        } else {
            Ok(bytes)
        }
    }
}

impl Drop for RunnerFiles {
    fn drop(&mut self) {
        drop((self.stdin.take(), self.stdout.take(), self.stderr.take()));
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[cfg(windows)]
fn platform_execute(request: ExecutionRequest<'_>) -> Result<ProcessOutput, String> {
    windows_lifecycle::execute(request)
}

#[cfg(unix)]
fn platform_execute(request: ExecutionRequest<'_>) -> Result<ProcessOutput, String> {
    unix_lifecycle::execute(request)
}

impl ProcessAdapter for NativeProcessAdapter {
    fn execute(&self, request: ExecutionRequest<'_>) -> Result<ProcessOutput, String> {
        platform_execute(request)
    }
}

#[derive(Debug)]
enum ValidatorDecision {
    Allow,
    Deny(Vec<ValidatorFinding>),
}

fn validate_output(
    validator: &ValidatorConfig,
    output: ProcessOutput,
) -> Result<ValidatorDecision, Diagnostic> {
    if !output.status.success() {
        return Err(runner_error(
            &validator.name,
            format!("process exited with status {}", output.status),
        ));
    }
    validate_result(validator, &output.stdout)
}

fn validate_result(
    validator: &ValidatorConfig,
    stdout: &[u8],
) -> Result<ValidatorDecision, Diagnostic> {
    let text = std::str::from_utf8(stdout)
        .map_err(|_| runner_error(&validator.name, "stdout is not valid UTF-8"))?;
    let json = parse_json(text)
        .map_err(|error| runner_error(&validator.name, format!("invalid result JSON: {error}")))?;
    reject_duplicate_keys(&json)
        .map_err(|error| runner_error(&validator.name, format!("invalid result JSON: {error}")))?;
    let fields = object_fields(&json, &["version", "decision", "diagnostics"])
        .map_err(|error| runner_error(&validator.name, error))?;
    let version = required_integer(fields, "version")
        .map_err(|error| runner_error(&validator.name, error))?;
    if version != VERSION {
        return Err(runner_error(
            &validator.name,
            "result version is unsupported",
        ));
    }
    let decision = required_string(fields, "decision")
        .map_err(|error| runner_error(&validator.name, error))?;
    let diagnostics = required_array(fields, "diagnostics")
        .map_err(|error| runner_error(&validator.name, error))?;
    let parsed = diagnostics
        .iter()
        .map(|value| parse_denial_diagnostic(value, validator.max_diagnostic_bytes))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| runner_error(&validator.name, error))?;
    match decision {
        "allow" if parsed.is_empty() => Ok(ValidatorDecision::Allow),
        "allow" => Err(runner_error(
            &validator.name,
            "allow result must have no diagnostics",
        )),
        "deny" if parsed.is_empty() => Err(runner_error(
            &validator.name,
            "deny result must contain a diagnostic",
        )),
        "deny" => Ok(ValidatorDecision::Deny(parsed)),
        _ => Err(runner_error(
            &validator.name,
            "result decision is unsupported",
        )),
    }
}

fn object_fields<'a>(value: &'a Json, allowed: &[&str]) -> Result<&'a [(String, Json)], String> {
    let fields = value
        .as_obj()
        .ok_or_else(|| "result must be an object".to_string())?;
    if let Some((key, _)) = fields
        .iter()
        .find(|(key, _)| !allowed.contains(&key.as_str()))
    {
        return Err(format!("result contains unsupported field '{key}'"));
    }
    Ok(fields)
}

fn required_string<'a>(fields: &'a [(String, Json)], key: &str) -> Result<&'a str, String> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .and_then(|(_, value)| value.as_str())
        .ok_or_else(|| format!("result field '{key}' must be a string"))
}

fn required_integer(fields: &[(String, Json)], key: &str) -> Result<i64, String> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .and_then(|(_, value)| match value {
            Json::Int(value) => Some(*value),
            _ => None,
        })
        .ok_or_else(|| format!("result field '{key}' must be an integer"))
}

fn required_array<'a>(fields: &'a [(String, Json)], key: &str) -> Result<&'a [Json], String> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .and_then(|(_, value)| value.as_arr())
        .map(Vec::as_slice)
        .ok_or_else(|| format!("result field '{key}' must be an array"))
}

pub(crate) fn reject_duplicate_keys(value: &Json) -> Result<(), String> {
    match value {
        Json::Obj(fields) => {
            let mut names = BTreeSet::new();
            for (name, value) in fields {
                if !names.insert(name) {
                    return Err(format!("duplicate object key '{name}'"));
                }
                reject_duplicate_keys(value)?;
            }
        }
        Json::Arr(values) => {
            for value in values {
                reject_duplicate_keys(value)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn parse_denial_diagnostic(value: &Json, max_bytes: usize) -> Result<ValidatorFinding, String> {
    let fields = object_fields(value, &["issue", "details"])?;
    let issue = required_string(fields, "issue")?;
    if issue.is_empty() || issue.len() > max_bytes || issue.chars().any(|value| value.is_control())
    {
        return Err("diagnostic issue is invalid or too large".to_string());
    }
    let mut parsed_details = Vec::new();
    let mut rendered_bytes = issue.len();
    if let Some((_, details)) = fields.iter().find(|(name, _)| name == "details") {
        let pairs = details
            .as_obj()
            .ok_or_else(|| "diagnostic details must be an object".to_string())?;
        for (key, value) in pairs {
            if key.is_empty() || key.chars().any(|value| value.is_control()) {
                return Err("diagnostic detail key is invalid".to_string());
            }
            let value = value
                .as_str()
                .ok_or_else(|| "diagnostic detail values must be strings".to_string())?;
            rendered_bytes += 4 + key.len() + value.len();
            if rendered_bytes > max_bytes {
                return Err("diagnostic is too large".to_string());
            }
            parsed_details.push((key.clone(), value.to_string()));
        }
    }
    Ok(ValidatorFinding {
        issue: issue.to_string(),
        details: parsed_details,
    })
}

fn candidate_request(context: &ValidationContext<'_>) -> String {
    let mut output = String::new();
    output.push_str("{\"version\":1,\"intent\":{\"command\":");
    push_json_string(&mut output, context.intent().command());
    output.push_str(",\"root\":");
    push_json_string(&mut output, context.intent().root());
    output.push_str("},\"before\":");
    push_artifacts(&mut output, context.before());
    output.push_str(",\"candidate\":");
    push_artifacts(&mut output, context.candidate());
    output.push_str(",\"delta\":[");
    for (index, delta) in context.delta().iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("{\"name\":");
        push_json_string(&mut output, delta.name());
        output.push_str(",\"before_sha256\":");
        push_optional_string(&mut output, delta.before_hash());
        output.push_str(",\"candidate_sha256\":");
        push_optional_string(&mut output, delta.candidate_hash());
        output.push('}');
    }
    output.push_str("],\"staged_artifacts\":[");
    for (index, name) in context.staged_artifacts().iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        push_json_string(&mut output, name);
    }
    output.push_str("]}\n");
    output
}

fn full_state_request(ctx: &impl CommandContext, current: &ManagedCandidate) -> String {
    let mut output = String::new();
    output.push_str("{\"version\":1,\"intent\":{\"command\":\"validate\",\"root\":");
    push_json_string(&mut output, &abspath(ctx.root()));
    output.push_str(",\"mode\":\"full-state\"},\"before\":");
    push_artifacts(&mut output, current);
    output.push_str(",\"candidate\":");
    push_artifacts(&mut output, current);
    output.push_str(",\"delta\":[],\"staged_artifacts\":[]}\n");
    output
}

fn push_artifacts(output: &mut String, candidate: &ManagedCandidate) {
    output.push('[');
    for (index, name) in NAMES.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("{\"name\":");
        push_json_string(output, name);
        match candidate.get(name) {
            Some(bytes) => {
                output.push_str(",\"present\":true,\"sha256\":");
                push_json_string(output, &checksum_bytes(bytes));
                output.push_str(",\"bytes\":[");
                for (byte_index, byte) in bytes.iter().enumerate() {
                    if byte_index > 0 {
                        output.push(',');
                    }
                    output.push_str(&byte.to_string());
                }
                output.push(']');
            }
            None => output.push_str(",\"present\":false,\"sha256\":null,\"bytes\":null"),
        }
        output.push('}');
    }
    output.push(']');
}

fn push_optional_string(output: &mut String, value: Option<&str>) {
    match value {
        Some(value) => push_json_string(output, value),
        None => output.push_str("null"),
    }
}

fn push_json_string(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{08}' => output.push_str("\\b"),
            '\u{0c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if value < '\u{20}' => {
                output.push_str(&format!("\\u{:04x}", value as u32));
            }
            value => output.push(value),
        }
    }
    output.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic_code::Code;

    fn config() -> ValidatorConfig {
        ValidatorConfig {
            name: "fixture".to_string(),
            command: vec!["fixture".to_string()],
            project: None,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            max_stdout_bytes: DEFAULT_STDOUT_BYTES,
            max_stderr_bytes: DEFAULT_STDERR_BYTES,
            max_diagnostic_bytes: DEFAULT_DIAGNOSTIC_BYTES,
        }
    }

    #[test]
    fn empty_and_ordered_configuration_parse() {
        assert!(parse_validator_file("").unwrap().is_empty());
        let parsed = parse_validator_file(
            "[[validators]]\nname=\"first\"\ncommand=[\"one\"]\n\
             [[validators]]\nname=\"second\"\ncommand=[\"two\", \"arg\"]\n",
        )
        .unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "first");
        assert_eq!(parsed[1].name, "second");
        assert_eq!(parsed[0].timeout_ms, DEFAULT_TIMEOUT_MS);
        assert_eq!(parsed[0].max_stdout_bytes, DEFAULT_STDOUT_BYTES);
        assert_eq!(parsed[0].max_stderr_bytes, DEFAULT_STDERR_BYTES);
        assert_eq!(parsed[0].max_diagnostic_bytes, DEFAULT_DIAGNOSTIC_BYTES);
    }

    #[test]
    fn configuration_rejects_unknowns_and_invalid_limits() {
        let unknown = "[[validators]]\nname=\"one\"\ncommand=[\"one\"]\nprofile=\"x\"\n";
        assert_eq!(
            parse_validator_file(unknown).unwrap_err().code,
            Code::System
        );
        let invalid = "[[validators]]\nname=\"one\"\ncommand=[]\ntimeout_ms=0\n";
        assert_eq!(
            parse_validator_file(invalid).unwrap_err().code,
            Code::System
        );
        assert_eq!(
            parse_validator_file("[[validators").unwrap_err().code,
            Code::System
        );
    }

    #[test]
    fn configuration_requires_array_of_table_source_shape() {
        for invalid in [
            "validators=[]",
            "validators=[{name=\"x\",command=[\"x\"]}]",
            "validators={name=\"x\",command=[\"x\"]}",
            "[validators]\nname=\"x\"\ncommand=[\"x\"]",
            "[validators.x]\nname=\"x\"\ncommand=[\"x\"]",
            "[[\"validators\"]]\nname=\"x\"\ncommand=[\"x\"]",
            "[['validators']]\nname=\"x\"\ncommand=[\"x\"]",
            "[[root.\"validators\"]]\nname=\"x\"\ncommand=[\"x\"]",
        ] {
            assert_eq!(
                parse_validator_file(invalid).unwrap_err().code,
                Code::System
            );
        }
        let valid = "# [[\"validators\"]]\n [[ validators ]] # trailing\n name=\"x\"\n command=[\"[[validators]]\"]\n";
        assert_eq!(parse_validator_file(valid).unwrap().len(), 1);
    }

    #[test]
    fn configuration_limit_boundaries_are_exact() {
        for timeout in [1, MAX_TIMEOUT_MS] {
            let mut validator = config();
            validator.timeout_ms = timeout;
            assert!(validate_config(&validator).is_ok());
        }
        for timeout in [0, MAX_TIMEOUT_MS + 1] {
            let mut validator = config();
            validator.timeout_ms = timeout;
            assert_eq!(validate_config(&validator).unwrap_err().code, Code::System);
        }
        for field in ["stdout", "stderr"] {
            for value in [1, MAX_OUTPUT_BYTES] {
                let mut validator = config();
                if field == "stdout" {
                    validator.max_stdout_bytes = value;
                } else {
                    validator.max_stderr_bytes = value;
                }
                assert!(validate_config(&validator).is_ok());
            }
            for value in [0, MAX_OUTPUT_BYTES + 1] {
                let mut validator = config();
                if field == "stdout" {
                    validator.max_stdout_bytes = value;
                } else {
                    validator.max_stderr_bytes = value;
                }
                assert_eq!(validate_config(&validator).unwrap_err().code, Code::System);
            }
        }
        for value in [1, MAX_DIAGNOSTIC_BYTES] {
            let mut validator = config();
            validator.max_diagnostic_bytes = value;
            assert!(validate_config(&validator).is_ok());
        }
        for value in [0, MAX_DIAGNOSTIC_BYTES + 1] {
            let mut validator = config();
            validator.max_diagnostic_bytes = value;
            assert_eq!(validate_config(&validator).unwrap_err().code, Code::System);
        }
        for name in ["x".to_string(), "x".repeat(128)] {
            let mut validator = config();
            validator.name = name;
            assert!(validate_config(&validator).is_ok());
        }
        for name in ["".to_string(), "x".repeat(129), "x\n".to_string()] {
            let mut validator = config();
            validator.name = name;
            assert_eq!(validate_config(&validator).unwrap_err().code, Code::System);
        }
        for command in [
            vec!["x".to_string()],
            vec!["x".to_string(); MAX_COMMAND_PARTS],
        ] {
            let mut validator = config();
            validator.command = command;
            assert!(validate_config(&validator).is_ok());
        }
        for command in [
            Vec::new(),
            vec!["x".to_string(); MAX_COMMAND_PARTS + 1],
            vec![String::new()],
            vec!["x".repeat(MAX_COMMAND_PART_BYTES + 1)],
            vec!["x\0".to_string()],
        ] {
            let mut validator = config();
            validator.command = command;
            assert_eq!(validate_config(&validator).unwrap_err().code, Code::System);
        }
        let mut validator = config();
        validator.command = vec!["x".repeat(MAX_COMMAND_PART_BYTES)];
        assert!(validate_config(&validator).is_ok());
    }

    #[test]
    fn command_substitution_uses_supplied_canonical_directory() {
        let mut validator = config();
        validator.command = vec![
            "${config_dir}/path with spaces/tool".to_string(),
            "--root=${config_dir}".to_string(),
        ];
        let directory = Path::new("canonical target");
        let resolved = resolve_command(&validator, directory);
        assert_eq!(resolved[0], "canonical target/path with spaces/tool");
        assert_eq!(resolved[1], "--root=canonical target");
    }

    #[test]
    fn result_schema_accepts_allow_and_preserves_denial_findings() {
        let validator = config();
        let allow = br#"{"version":1,"decision":"allow","diagnostics":[]}"#;
        assert!(validate_result(&validator, allow).is_ok());
        let deny = br#"{"version":1,"decision":"deny","diagnostics":[{"issue":"policy rejected","details":{"rule":"one"}}]}"#;
        let ValidatorDecision::Deny(findings) = validate_result(&validator, deny).unwrap() else {
            panic!("expected denial");
        };
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].issue, "policy rejected");
        assert_eq!(
            findings[0].details,
            vec![("rule".to_string(), "one".to_string())]
        );
    }

    #[test]
    fn result_schema_rejects_version_ambiguity_and_bounds() {
        let validator = config();
        for invalid in [
            br#""#.as_slice(),
            br#"{}"#,
            br#"{"version":1,"version":1,"decision":"allow","diagnostics":[]}"#,
            br#"{"version":1,"decision":"allow","diagnostics":[]} {}"#,
            br#"{"version":2,"decision":"allow","diagnostics":[]}"#,
            br#"{"version":1.0,"decision":"allow","diagnostics":[]}"#,
            br#"{"version":"1","decision":"allow","diagnostics":[]}"#,
            br#"{"version":true,"decision":"allow","diagnostics":[]}"#,
            br#"{"protocol":"obsolete","decision":"allow","diagnostics":[]}"#,
            br#"{"version":1,"decision":"other","diagnostics":[]}"#,
            br#"{"version":1,"decision":"allow","diagnostics":[],"extra":true}"#,
        ] {
            assert_eq!(
                validate_result(&validator, invalid).unwrap_err().code,
                Code::System
            );
        }
        assert_eq!(
            validate_result(&validator, &[0xff]).unwrap_err().code,
            Code::System
        );
    }
}
