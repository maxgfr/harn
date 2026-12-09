use super::Policy;
use landlock::{
    ABI, AccessFs, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetStatus,
};
use std::{
    error::Error,
    fs::File,
    os::{fd::AsFd, unix::fs::MetadataExt},
};

pub(super) fn apply(policy: &Policy) -> Result<(), Box<dyn Error>> {
    // ABI 3 is the first version that also mediates truncation.
    let write = AccessFs::from_write(ABI::V3);
    let mut rules = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(write)?
        .create()
        .map_err(|e| format!("Landlock ABI 3 or newer is required: {e}"))?;
    for root in &policy.roots {
        let fd = PathFd::new(&root.path)?;
        let meta = File::from(fd.as_fd().try_clone_to_owned()?).metadata()?;
        if (meta.dev(), meta.ino()) != root.identity {
            return Err("sandbox root changed since startup".into());
        }
        rules = rules.add_rule(PathBeneath::new(fd, write))?;
    }
    for dev in ["/dev/null", "/dev/tty"] {
        let fd = PathFd::new(dev)?;
        rules = rules.add_rule(PathBeneath::new(
            fd,
            AccessFs::WriteFile | AccessFs::Truncate,
        ))?;
    }
    if rules.restrict_self()?.ruleset != RulesetStatus::FullyEnforced {
        return Err("Landlock ABI 3 or newer is required".into());
    }
    if !policy.network {
        // Landlock's earlier network ABIs cover only TCP. Block socket creation
        // and asynchronous socket operations for every protocol in this child.
        use nix::libc;
        use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
        let syscalls = [libc::SYS_socket, libc::SYS_io_uring_setup];
        let syscalls = syscalls.into_iter();
        // x32 uses the x86-64 audit architecture and a distinct syscall range.
        #[cfg(target_arch = "x86_64")]
        let syscalls = syscalls.flat_map(|n| [n, n | 0x4000_0000]);
        let rules = syscalls.map(|n| (n, Vec::new())).collect();
        let filter: BpfProgram = SeccompFilter::new(
            rules,
            SeccompAction::Allow,
            SeccompAction::Errno(libc::EPERM as u32),
            std::env::consts::ARCH.try_into()?,
        )?
        .try_into()?;
        seccompiler::apply_filter(&filter)?;
    }
    Ok(())
}
