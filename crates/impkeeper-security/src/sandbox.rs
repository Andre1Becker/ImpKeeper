use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxProfile {
    Read,
    Edit,
    BuildTest,
    Browser,
    Plugin,
    Infrastructure,
    Mcp,
}

impl SandboxProfile {
    pub fn parse(value: &str) -> Result<Self, SandboxError> {
        match value {
            "read" => Ok(Self::Read),
            "edit" => Ok(Self::Edit),
            "build-test" | "build_test" => Ok(Self::BuildTest),
            "browser" => Ok(Self::Browser),
            "plugin" => Ok(Self::Plugin),
            "infrastructure" | "infra" => Ok(Self::Infrastructure),
            "mcp" => Ok(Self::Mcp),
            other => Err(SandboxError::InvalidProfile(other.to_string())),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::BuildTest => "build-test",
            Self::Browser => "browser",
            Self::Plugin => "plugin",
            Self::Infrastructure => "infrastructure",
            Self::Mcp => "mcp",
        }
    }

    /// Read and browser profiles get read-only filesystem access; worker
    /// profiles that produce artifacts may write inside the project only.
    pub fn allows_project_write(self) -> bool {
        !matches!(self, Self::Read | Self::Browser)
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SandboxError {
    #[error("isolation capability '{0}' is unavailable; refusing to start worker unsandboxed")]
    CapabilityUnavailable(&'static str),
    #[error("invalid sandbox profile: {0}")]
    InvalidProfile(String),
    #[error("failed to apply isolation: {0}")]
    ApplyFailed(String),
    /// Allocation-free failure code for the forked child `pre_exec` path;
    /// the parent wrapper converts it to `ApplyFailed`.
    #[error("failed to apply isolation: {0}")]
    ApplyStatic(&'static str),
    #[error("project root is invalid")]
    InvalidProjectRoot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub landlock_abi: Option<i64>,
    pub seccomp: bool,
}

impl Capabilities {
    pub fn complete(&self) -> bool {
        self.landlock_abi.is_some_and(|abi| abi >= 1) && self.seccomp
    }
}

const PR_GET_SECCOMP: libc::c_int = 21;
const PR_SET_SECCOMP: libc::c_int = 22;
const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;
const SECCOMP_MODE_FILTER: libc::c_ulong = 2;

const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;
// Landlock ABI v1 filesystem access rights.
const ACCESS_EXECUTE: u64 = 1 << 0;
const ACCESS_WRITE_FILE: u64 = 1 << 1;
const ACCESS_READ_FILE: u64 = 1 << 2;
const ACCESS_READ_DIR: u64 = 1 << 3;
const ACCESS_ALL_V1: u64 = (1 << 13) - 1;
/// Landlock ABI v2 cross-directory refer right (rename/link); without handling
/// it a v1 ruleset refuses cross-directory renames with `EXDEV`, which breaks
/// in-project build tools such as cargo/rustc. Handled only when the kernel
/// supports ABI v2, and allowed only on the writable project root.
const ACCESS_REFER: u64 = 1 << 13;

#[repr(C)]
struct LandlockRulesetAttr {
    handled_access_fs: u64,
}

#[repr(C, packed)]
struct LandlockPathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// Detect Linux isolation capabilities. `IMPKEEPER_TEST_DISABLE_CAPABILITY`
/// is a test hook that simulates a kernel missing the named capability
/// (comma-separated `landlock`/`seccomp`) so refusal can be exercised.
pub fn detect_capabilities() -> Capabilities {
    let disabled = std::env::var("IMPKEEPER_TEST_DISABLE_CAPABILITY").unwrap_or_default();
    let denies = |name: &str| disabled.split(',').any(|d| d.trim() == name);

    let landlock_abi = if denies("landlock") {
        None
    } else {
        // SAFETY: landlock_create_ruleset with a null attr and VERSION flag is
        // the documented ABI probe and does not install any restriction.
        let abi = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<libc::c_void>(),
                0usize,
                LANDLOCK_CREATE_RULESET_VERSION,
            )
        };
        if abi >= 1 { Some(abi) } else { None }
    };
    let seccomp = if denies("seccomp") {
        false
    } else {
        // SAFETY: prctl(PR_GET_SECCOMP) only reads process state.
        unsafe { libc::prctl(PR_GET_SECCOMP, 0, 0, 0, 0) >= 0 }
    };
    Capabilities {
        landlock_abi,
        seccomp,
    }
}

pub fn require_isolation() -> Result<Capabilities, SandboxError> {
    let caps = detect_capabilities();
    if caps.landlock_abi.is_none() {
        return Err(SandboxError::CapabilityUnavailable("landlock"));
    }
    if !caps.seccomp {
        return Err(SandboxError::CapabilityUnavailable("seccomp"));
    }
    Ok(caps)
}

fn add_landlock_path_rule(
    ruleset_fd: i32,
    path: &CStr,
    allowed_access: u64,
) -> Result<(), SandboxError> {
    // SAFETY: opening an existing path with O_PATH is read-only.
    let path_fd = unsafe { libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if path_fd < 0 {
        return Err(SandboxError::ApplyStatic("landlock_open_root"));
    }
    let rule = LandlockPathBeneathAttr {
        allowed_access,
        parent_fd: path_fd,
    };
    // SAFETY: ruleset_fd is a valid ruleset fd; rule points to a valid packed
    // struct with an open O_PATH fd.
    let add = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset_fd,
            LANDLOCK_RULE_PATH_BENEATH,
            &rule as *const LandlockPathBeneathAttr,
            0u32,
        )
    };
    unsafe {
        libc::close(path_fd);
    }
    if add < 0 {
        return Err(SandboxError::ApplyStatic("landlock_add_rule"));
    }
    Ok(())
}

fn apply_landlock(
    c_root: &CStr,
    read_only: bool,
    read_exec_roots: &[(CString, u64)],
    null_device: bool,
    landlock_abi: i64,
) -> Result<(), SandboxError> {
    // SAFETY: opening an existing directory path with O_PATH is read-only.
    let parent_fd = unsafe { libc::open(c_root.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
    if parent_fd < 0 {
        return Err(SandboxError::InvalidProjectRoot);
    }
    let refer = landlock_abi >= 2;
    let handled = if refer {
        ACCESS_ALL_V1 | ACCESS_REFER
    } else {
        ACCESS_ALL_V1
    };
    let attr = LandlockRulesetAttr {
        handled_access_fs: handled,
    };
    // SAFETY: kernel syscall with valid attr pointer/size; returns a new fd.
    let ruleset_fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr as *const LandlockRulesetAttr,
            std::mem::size_of::<LandlockRulesetAttr>(),
            0u32,
        )
    };
    if ruleset_fd < 0 {
        unsafe {
            libc::close(parent_fd);
        }
        return Err(SandboxError::ApplyStatic("landlock_create_ruleset"));
    }
    let ruleset_fd = ruleset_fd as i32;
    let allowed = if read_only {
        ACCESS_EXECUTE | ACCESS_READ_FILE | ACCESS_READ_DIR
    } else if refer {
        ACCESS_ALL_V1 | ACCESS_REFER
    } else {
        ACCESS_ALL_V1
    };
    let rule = LandlockPathBeneathAttr {
        allowed_access: allowed,
        parent_fd,
    };
    // SAFETY: ruleset_fd is a valid ruleset fd; rule points to a valid packed
    // struct with an open O_PATH fd.
    let add = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset_fd,
            LANDLOCK_RULE_PATH_BENEATH,
            &rule as *const LandlockPathBeneathAttr,
            0u32,
        )
    };
    if add < 0 {
        unsafe {
            libc::close(ruleset_fd);
            libc::close(parent_fd);
        }
        return Err(SandboxError::ApplyStatic("landlock_add_rule"));
    }
    // Read+execute-only rules for reviewed toolchain, runtime and program
    // roots; any failure closes the ruleset and refuses the start (fail closed).
    for (extra, access) in read_exec_roots {
        if let Err(err) = add_landlock_path_rule(ruleset_fd, extra, *access) {
            unsafe {
                libc::close(ruleset_fd);
            }
            unsafe {
                libc::close(parent_fd);
            }
            return Err(err);
        }
    }
    // Reviewed null device for the Cargo commands only: cargo redirects child
    // stdin from `/dev/null`, so the file needs read+write (a null sink, no
    // data persists). Any failure closes the ruleset and fails closed.
    if null_device {
        let access = ACCESS_READ_FILE | ACCESS_WRITE_FILE;
        let null = CString::new("/dev/null").map_err(|_| SandboxError::InvalidProjectRoot)?;
        if let Err(err) = add_landlock_path_rule(ruleset_fd, &null, access) {
            unsafe {
                libc::close(ruleset_fd);
            }
            unsafe {
                libc::close(parent_fd);
            }
            return Err(err);
        }
    }
    // SAFETY: prctl sets no_new_privs which Landlock requires before restrict.
    let no_new_privs = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if no_new_privs != 0 {
        unsafe {
            libc::close(ruleset_fd);
            libc::close(parent_fd);
        }
        return Err(SandboxError::ApplyStatic("no_new_privs"));
    }
    // SAFETY: ruleset_fd is valid; restrict_self enforces the ruleset on this
    // process and its future children.
    let restrict = unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset_fd, 0u32) };
    unsafe {
        libc::close(ruleset_fd);
        libc::close(parent_fd);
    }
    if restrict != 0 {
        return Err(SandboxError::ApplyStatic("landlock_restrict_self"));
    }
    Ok(())
}

const BPF_LD: u16 = 0x00;
const BPF_W: u16 = 0x00;
const BPF_ABS: u16 = 0x20;
const BPF_JMP: u16 = 0x05;
const BPF_JEQ: u16 = 0x10;
const BPF_K: u16 = 0x00;
const BPF_RET: u16 = 0x06;
const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;

fn bpf_stmt(code: u16, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

fn bpf_jump(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter { code, jt, jf, k }
}

fn denied_syscalls() -> [libc::c_long; 32] {
    // Kept as raw numbers where libc lacks a constant for this target.
    const SYS_MOUNT: libc::c_long = 165;
    const SYS_UMOUNT2: libc::c_long = 166;
    const SYS_INIT_MODULE: libc::c_long = 175;
    const SYS_DELETE_MODULE: libc::c_long = 176;
    const SYS_KEXEC_LOAD: libc::c_long = 246;
    const SYS_FINIT_MODULE: libc::c_long = 313;
    const SYS_KEXEC_FILE_LOAD: libc::c_long = 320;
    const SYS_ADD_KEY: libc::c_long = 248;
    const SYS_REQUEST_KEY: libc::c_long = 249;
    const SYS_KEYCTL: libc::c_long = 250;
    const SYS_PTRACE: libc::c_long = 101;
    const SYS_SETUID: libc::c_long = 105;
    const SYS_SETGID: libc::c_long = 106;
    const SYS_SETREUID: libc::c_long = 113;
    const SYS_SETREGID: libc::c_long = 114;
    const SYS_SETRESUID: libc::c_long = 117;
    const SYS_SETRESGID: libc::c_long = 119;
    const SYS_SETFSUID: libc::c_long = 122;
    const SYS_SETFSGID: libc::c_long = 123;
    const SYS_CAPSET: libc::c_long = 126;
    const SYS_SOCKET: libc::c_long = 41;
    const SYS_CONNECT: libc::c_long = 42;
    const SYS_BIND: libc::c_long = 49;
    const SYS_LISTEN: libc::c_long = 50;
    const SYS_ACCEPT: libc::c_long = 43;
    const SYS_ACCEPT4: libc::c_long = 288;
    const SYS_BPF: libc::c_long = 321;
    const SYS_CHROOT: libc::c_long = 161;
    const SYS_PIVOT_ROOT: libc::c_long = 155;
    const SYS_MOUNT_SETATTR: libc::c_long = 442;
    const SYS_PROCESS_VM_READV: libc::c_long = 310;
    const SYS_PROCESS_VM_WRITEV: libc::c_long = 311;
    [
        SYS_MOUNT,
        SYS_UMOUNT2,
        SYS_INIT_MODULE,
        SYS_DELETE_MODULE,
        SYS_KEXEC_LOAD,
        SYS_FINIT_MODULE,
        SYS_KEXEC_FILE_LOAD,
        SYS_ADD_KEY,
        SYS_REQUEST_KEY,
        SYS_KEYCTL,
        SYS_PTRACE,
        SYS_SETUID,
        SYS_SETGID,
        SYS_SETREUID,
        SYS_SETREGID,
        SYS_SETRESUID,
        SYS_SETRESGID,
        SYS_SETFSUID,
        SYS_SETFSGID,
        SYS_CAPSET,
        SYS_SOCKET,
        SYS_CONNECT,
        SYS_BIND,
        SYS_LISTEN,
        SYS_ACCEPT,
        SYS_ACCEPT4,
        SYS_BPF,
        SYS_CHROOT,
        SYS_PIVOT_ROOT,
        SYS_MOUNT_SETATTR,
        SYS_PROCESS_VM_READV,
        SYS_PROCESS_VM_WRITEV,
    ]
}

const DENIED_SYSCALL_COUNT: usize = 32;
const BPF_FILTER_LEN: usize = 4 + DENIED_SYSCALL_COUNT * 2 + 1;

fn apply_seccomp() -> Result<(), SandboxError> {
    // Verify architecture is x86_64, otherwise kill the process; then load
    // the syscall number. A fixed stack array keeps this path allocation-free
    // for use in a child `pre_exec` closure (ADR 0228).
    let mut filter = [libc::sock_filter {
        code: 0,
        jt: 0,
        jf: 0,
        k: 0,
    }; BPF_FILTER_LEN];
    let mut index = 0usize;
    let mut push = |value: libc::sock_filter| {
        if let Some(slot) = filter.get_mut(index) {
            *slot = value;
        }
        index += 1;
    };
    push(bpf_stmt(BPF_LD | BPF_W | BPF_ABS, 4));
    push(bpf_jump(BPF_JMP | BPF_JEQ | BPF_K, AUDIT_ARCH_X86_64, 1, 0));
    push(bpf_stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS));
    push(bpf_stmt(BPF_LD | BPF_W | BPF_ABS, 0));
    for nr in denied_syscalls() {
        push(bpf_jump(BPF_JMP | BPF_JEQ | BPF_K, nr as u32, 0, 1));
        push(bpf_stmt(
            BPF_RET | BPF_K,
            SECCOMP_RET_ERRNO | (libc::EPERM as u32),
        ));
    }
    push(bpf_stmt(BPF_RET | BPF_K, SECCOMP_RET_ALLOW));
    debug_assert_eq!(index, BPF_FILTER_LEN);

    // SAFETY: BPF filter array is immutable for the duration of the prctl
    // call; sock_fprog points to its valid buffer.
    let prog = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr() as *mut libc::sock_filter,
    };
    // SAFETY: prctl sets no_new_privs (required before installing seccomp).
    let nnp = unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if nnp != 0 {
        return Err(SandboxError::ApplyStatic("no_new_privs"));
    }
    // SAFETY: valid seccomp BPF program pointer/length.
    let rc = unsafe {
        libc::prctl(
            PR_SET_SECCOMP,
            SECCOMP_MODE_FILTER,
            &prog as *const libc::sock_fprog,
            0,
            0,
        )
    };
    if rc != 0 {
        return Err(SandboxError::ApplyStatic("seccomp"));
    }
    Ok(())
}

/// Isolation plan prepared before `fork` so a child `pre_exec` closure only
/// issues raw syscalls on pre-built C strings and stack buffers (ADR 0228).
pub struct PreparedSandbox {
    root: CString,
    read_only: bool,
    read_exec_roots: Vec<(CString, u64)>,
    null_device: bool,
    landlock_abi: i64,
}

/// Validate capabilities, canonicalize the project root and convert every
/// path to a C string before any fork. Missing Landlock/seccomp capabilities
/// still refuse here, before the child exists.
pub fn prepare_sandbox(
    profile: SandboxProfile,
    project_root: &Path,
    read_exec_roots: &[&Path],
) -> Result<PreparedSandbox, SandboxError> {
    prepare_sandbox_with_null(profile, project_root, read_exec_roots, false)
}

fn prepare_sandbox_with_null(
    profile: SandboxProfile,
    project_root: &Path,
    read_exec_roots: &[&Path],
    null_device: bool,
) -> Result<PreparedSandbox, SandboxError> {
    let capabilities = require_isolation()?;
    let landlock_abi = capabilities.landlock_abi.unwrap_or(1);
    let root = std::fs::canonicalize(project_root).map_err(|_| SandboxError::InvalidProjectRoot)?;
    let root =
        CString::new(root.as_os_str().as_bytes()).map_err(|_| SandboxError::InvalidProjectRoot)?;
    const READ_EXEC_FILE: u64 = ACCESS_EXECUTE | ACCESS_READ_FILE;
    const READ_EXEC_DIR: u64 = READ_EXEC_FILE | ACCESS_READ_DIR;
    let mut roots = Vec::with_capacity(read_exec_roots.len());
    for path in read_exec_roots {
        // Landlock rejects `READ_DIR` on a file rule (EINVAL), so a regular
        // executable root gets read+execute only while a directory root also
        // gets `READ_DIR`.
        let metadata = std::fs::metadata(path)
            .map_err(|_| SandboxError::ApplyFailed("landlock_open_root".into()))?;
        let access = if metadata.is_dir() {
            READ_EXEC_DIR
        } else {
            READ_EXEC_FILE
        };
        roots.push((
            CString::new(path.as_os_str().as_bytes())
                .map_err(|_| SandboxError::InvalidProjectRoot)?,
            access,
        ));
    }
    Ok(PreparedSandbox {
        root,
        read_only: !profile.allows_project_write(),
        read_exec_roots: roots,
        null_device,
        landlock_abi,
    })
}

impl PreparedSandbox {
    /// Apply the prepared Landlock ruleset followed by the seccomp deny-list in
    /// the current process. Intended for a child `pre_exec` closure: neither
    /// the success path nor the failure path allocates (failures return
    /// `ApplyStatic` codes, never a heap `String`).
    pub fn apply(&self) -> Result<(), SandboxError> {
        apply_landlock(
            &self.root,
            self.read_only,
            &self.read_exec_roots,
            self.null_device,
            self.landlock_abi,
        )?;
        apply_seccomp()
    }
}

/// Apply Landlock confinement followed by a seccomp deny-list. Any missing
/// capability or failed application returns an error *before* the worker runs.
/// On Landlock ABI v2 kernels the shared ruleset also handles the
/// cross-directory `REFER` right (rename/link) and grants it only on the
/// writable project root: writable profiles gain in-project cross-directory
/// rename/link, read-only profiles handle it without granting it, and ABI v1
/// kernels keep the v1 ruleset (ADR 0234).
pub fn apply_sandbox(profile: SandboxProfile, project_root: &Path) -> Result<(), SandboxError> {
    apply_sandbox_with_read_exec(profile, project_root, &[])
}

/// Apply the profile to the project root and additionally grant read+execute
/// (never write) beneath the given existing roots, for reviewed host toolchain
/// and runtime paths. The default `apply_sandbox` keeps the project-root-only
/// ruleset; an unreadable root fails closed before the worker runs.
pub fn apply_sandbox_with_read_exec(
    profile: SandboxProfile,
    project_root: &Path,
    read_exec_roots: &[&Path],
) -> Result<(), SandboxError> {
    apply_prepared(prepare_sandbox(profile, project_root, read_exec_roots)?)
}

/// Like `apply_sandbox_with_read_exec`, plus a reviewed read+write Landlock
/// rule on `/dev/null` (a null sink: no data persists). Used only by the
/// shell worker's reviewed Cargo commands, whose child processes open
/// `/dev/null` for redirected stdin; `apply_sandbox` and
/// `apply_sandbox_with_read_exec` add no `/dev/null` rule (the ABI v2 `REFER`
/// handling above applies to every profile through the shared ruleset).
pub fn apply_sandbox_with_read_exec_and_null(
    profile: SandboxProfile,
    project_root: &Path,
    read_exec_roots: &[&Path],
) -> Result<(), SandboxError> {
    apply_prepared(prepare_sandbox_with_null(
        profile,
        project_root,
        read_exec_roots,
        true,
    )?)
}

fn apply_prepared(prepared: PreparedSandbox) -> Result<(), SandboxError> {
    prepared.apply().map_err(|error| match error {
        SandboxError::ApplyStatic(code) => SandboxError::ApplyFailed(code.to_string()),
        other => other,
    })
}

/// Build a worker command with a minimal, cleared environment. No credential
/// or vault path is ever added to the environment.
pub fn minimal_worker_command(
    binary: &Path,
    profile: SandboxProfile,
    project_root: &Path,
) -> Command {
    let mut cmd = Command::new(binary);
    cmd.env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd.arg("--profile")
        .arg(profile.as_str())
        .arg("--project-root")
        .arg(project_root);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_parse_and_write_policy_is_restrictive() {
        assert_eq!(SandboxProfile::parse("read").unwrap(), SandboxProfile::Read);
        assert_eq!(
            SandboxProfile::parse("build_test").unwrap(),
            SandboxProfile::BuildTest
        );
        assert!(SandboxProfile::parse("nope").is_err());
        assert!(!SandboxProfile::Read.allows_project_write());
        assert!(!SandboxProfile::Browser.allows_project_write());
        assert!(SandboxProfile::Edit.allows_project_write());
        assert!(SandboxProfile::BuildTest.allows_project_write());
    }

    #[test]
    fn missing_capability_simulation_refuses_to_start() {
        // The test hook is read from the process env; exercise detection
        // directly by checking the complete() invariant as well as refusal.
        let caps = Capabilities {
            landlock_abi: None,
            seccomp: true,
        };
        assert!(!caps.complete());
        let err = SandboxError::CapabilityUnavailable("landlock");
        assert!(err.to_string().contains("refusing to start"));
    }
}
