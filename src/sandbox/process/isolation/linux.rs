//! Classic BPF for a single-threaded, non-JIT interpreter. Unknown syscall
//! numbers (including x32 numbers) fail closed. No path interpretation.
use super::{check_deny, lower_limit, Result};
use libc::{self as c, sock_filter as Insn};
use std::io;

pub const PROFILE: &str = "linux-seccomp-v2";
#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e; // AUDIT_ARCH_X86_64
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7; // AUDIT_ARCH_AARCH64
const ALLOW: u32 = c::SECCOMP_RET_ALLOW;
const DENY: u32 = c::SECCOMP_RET_ERRNO | c::EPERM as u32;

// linux/seccomp.h: u32 nr, u32 arch, u64 ip, u64 args[6]. Both supported
// ABIs are little-endian. Compare the low word of int arguments, just as
// the syscall does. Each rule terminates or leaves the syscall number in A.
fn load(offset: u32) -> Insn {
    Insn {
        code: 0x20,
        jt: 0,
        jf: 0,
        k: offset,
    }
}
fn eq(word: u32, jt: u8, jf: u8) -> Insn {
    Insn {
        code: 0x15,
        jt,
        jf,
        k: word,
    }
}
fn bits(mask: u32, jt: u8, jf: u8) -> Insn {
    Insn {
        code: 0x45,
        jt,
        jf,
        k: mask,
    }
}
fn ret(k: u32) -> Insn {
    Insn {
        code: 0x06,
        jt: 0,
        jf: 0,
        k,
    }
}

fn filter() -> Vec<Insn> {
    let mut p = vec![
        load(4),
        eq(ARCH, 1, 0),
        ret(c::SECCOMP_RET_KILL_PROCESS),
        load(0),
    ];
    for (nr, fd) in [(c::SYS_read, 0), (c::SYS_write, 1), (c::SYS_writev, 1)] {
        p.extend([
            eq(nr as u32, 0, 4),
            load(16),
            eq(fd, 0, 1),
            ret(ALLOW),
            ret(DENY),
        ]);
    }
    // No file mappings or executable memory. Anonymous pages, allocator
    // protection changes and moving the process's own pages are sufficient.
    p.extend([
        eq(c::SYS_mmap as u32, 0, 6),
        load(40),
        bits(c::MAP_ANONYMOUS as u32, 0, 3),
        load(32),
        bits(c::PROT_EXEC as u32, 1, 0),
        ret(ALLOW),
        ret(DENY),
        eq(c::SYS_mprotect as u32, 0, 4),
        load(32),
        bits(c::PROT_EXEC as u32, 1, 0),
        ret(ALLOW),
        ret(DENY),
    ]);
    for nr in [
        c::SYS_brk,
        c::SYS_munmap,
        c::SYS_mremap,
        c::SYS_madvise,
        c::SYS_clock_gettime,
        c::SYS_gettimeofday,
        c::SYS_getrandom,
        c::SYS_futex,
        c::SYS_sched_yield,
        c::SYS_gettid,
        c::SYS_getpid,
        c::SYS_sigaltstack,
        c::SYS_rt_sigreturn,
        c::SYS_rt_sigprocmask,
        c::SYS_rt_sigaction,
        c::SYS_exit,
        c::SYS_exit_group,
        c::SYS_close,
    ] {
        p.extend([eq(nr as u32, 0, 1), ret(ALLOW)]);
    }
    p.push(ret(DENY));
    p
}

pub(super) fn enter(memory: u64) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    lower_limit(c::RLIMIT_CORE, 0)?;
    lower_limit(c::RLIMIT_AS, memory)?;
    // RLIMIT_AS prevents growth and does not unmap existing pages. Reject
    // an installed image that already exceeds its reservation.
    let stat = std::fs::read_to_string("/proc/self/statm").map_err(|e| e.to_string())?;
    // SAFETY: sysconf takes the name of a process-wide configuration value.
    let page_size = unsafe { c::sysconf(c::_SC_PAGESIZE) };
    let image = stat
        .split_whitespace()
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .and_then(|pages| pages.checked_mul(page_size as u64));
    if page_size <= 0 || !matches!(image, Some(size) if size <= memory) {
        return Err("initial worker image exceeds address space limit".into());
    }
    let mut instructions = filter();
    let program = c::sock_fprog {
        len: instructions
            .len()
            .try_into()
            .map_err(|_| "policy too long")?,
        filter: instructions.as_mut_ptr(),
    };
    // SAFETY: single-threaded, newly exec'd process. Retain only stdio.
    // No descriptors above 2 are owned by the CLI. The kernel copies our
    // live, correctly sized program during the synchronous seccomp call.
    let rc = unsafe {
        if c::syscall(c::SYS_close_range, 3u32, u32::MAX, 0u32) != 0
            || c::prctl(c::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || c::prctl(c::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
        {
            return Err(format!(
                "Linux worker setup: {}",
                io::Error::last_os_error()
            ));
        }
        c::syscall(
            c::SYS_seccomp,
            c::SECCOMP_SET_MODE_FILTER,
            c::SECCOMP_FILTER_FLAG_TSYNC,
            &program,
        )
    };
    if rc != 0 {
        return Err(format!(
            "Linux worker filter rejected ({rc}): {}",
            io::Error::last_os_error()
        ));
    }
    check_deny(&exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Interpret only the four opcodes emitted here. Verify all jump offsets,
    // syscall numbers, argument offsets and wrong-architecture behavior.
    fn decide(arch: u32, nr: i64, args: [u32; 4]) -> u32 {
        let p = filter();
        let mut a = 0;
        let mut pc = 0;
        loop {
            let op = &p[pc];
            pc += 1;
            match op.code {
                0x20 => {
                    a = match op.k {
                        0 => nr as u32,
                        4 => arch,
                        k => args[((k - 16) / 8) as usize],
                    }
                }
                0x15 | 0x45 => {
                    let hit = if op.code == 0x15 {
                        a == op.k
                    } else {
                        a & op.k != 0
                    };
                    pc += if hit { op.jt } else { op.jf } as usize;
                }
                0x06 => return op.k,
                _ => panic!("unexpected filter opcode"),
            }
        }
    }
    #[test]
    fn only_private_pipes_and_nonexecutable_allocations() {
        assert_eq!(decide(!ARCH, 0, [0; 4]), c::SECCOMP_RET_KILL_PROCESS);
        for nr in [
            c::SYS_socket,
            c::SYS_bind,
            c::SYS_connect,
            c::SYS_openat,
            c::SYS_execve,
            c::SYS_clone,
            c::SYS_ptrace,
            c::SYS_kill,
            c::SYS_prctl,
            c::SYS_dup,
            c::SYS_ioctl,
            c::SYS_seccomp,
            c::SYS_prlimit64,
            c::SYS_write | 0x40000000,
        ] {
            assert_eq!(decide(ARCH, nr, [0; 4]), DENY);
        }
        for fd in 0..5 {
            assert_eq!(decide(ARCH, c::SYS_read, [fd, 0, 0, 0]) == ALLOW, fd == 0);
            assert_eq!(decide(ARCH, c::SYS_write, [fd, 0, 0, 0]) == ALLOW, fd == 1);
        }
        for (prot, flags) in [(0, 0), (1, 32), (3, 32), (4, 32), (7, 32)] {
            let args = [0, 0, prot, flags];
            assert_eq!(
                decide(ARCH, c::SYS_mmap, args) == ALLOW,
                flags == 32 && prot & 4 == 0
            );
            assert_eq!(decide(ARCH, c::SYS_mprotect, args) == ALLOW, prot & 4 == 0);
        }
        assert_eq!(decide(ARCH, c::SYS_exit_group, [0; 4]), ALLOW);
    }
}
