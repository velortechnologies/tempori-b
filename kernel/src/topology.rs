//! Static QEMU virt policy. Dense Aff0 IDs; CPU0 owns housekeeping.
pub const MAX_CPUS: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Shared,
    Isolated,
    Dedicated,
    Bare,
}
impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Isolated => "isolated",
            Self::Dedicated => "dedicated",
            Self::Bare => "bare",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub count: usize,
    pub roles: [Role; MAX_CPUS],
    pub probe: bool,
}
fn number(s: &[u8]) -> Result<usize, &'static str> {
    match s {
        [n @ b'0'..=b'8'] => Ok((n - b'0') as usize),
        _ => Err("invalid CPU number"),
    }
}
pub fn parse(args: &[u8]) -> Result<Plan, &'static str> {
    let mut p = Plan {
        count: 1,
        roles: [Role::Shared; MAX_CPUS],
        probe: false,
    };
    let mut seen = [false; 4];
    for word in args.split(|b| b.is_ascii_whitespace() || *b == 0) {
        let Some(i) = word.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = match &word[..i] {
            b"smp" => 0,
            b"isolated" => 1,
            b"dedicated" => 2,
            b"bare" => 3,
            _ => continue,
        };
        if core::mem::replace(&mut seen[key], true) {
            return Err("duplicate CPU option");
        }
        let val = &word[i + 1..];
        if key == 0 {
            if val == b"probe" {
                p.probe = true;
            } else {
                p.count = number(val)?;
                if p.count == 0 {
                    return Err("no CPUs");
                }
            }
            continue;
        }
        for range in val.split(|&b| b == b',') {
            let mut parts = range.split(|&b| b == b'-');
            let lo = number(parts.next().unwrap_or_default())?;
            let hi = parts.next().map(number).transpose()?.unwrap_or(lo);
            if parts.next().is_some() || lo == 0 || hi < lo || hi >= MAX_CPUS {
                return Err("invalid CPU range");
            }
            for role in &mut p.roles[lo..=hi] {
                if *role != Role::Shared {
                    return Err("overlapping CPU roles");
                }
                *role = if key == 1 {
                    Role::Isolated
                } else if key == 3 {
                    Role::Bare
                } else {
                    Role::Dedicated
                };
            }
        }
    }
    if p.roles[p.count..].iter().any(|r| *r != Role::Shared) {
        return Err("role outside active CPUs");
    }
    bare_locks(&p, args)?;
    Ok(p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        let p = parse(b"isolated=2-4,6 smp=8 dedicated=7").unwrap();
        assert_eq!(
            p.roles,
            [
                Role::Shared,
                Role::Shared,
                Role::Isolated,
                Role::Isolated,
                Role::Isolated,
                Role::Shared,
                Role::Isolated,
                Role::Dedicated
            ]
        );
        assert!(parse(b"smp=probe").unwrap().probe);
        assert_eq!(parse(b"").unwrap().count, 1);
    }
    #[test]
    fn invalid() {
        for x in [
            "smp=0",
            "smp=9",
            "smp=2 isolated=0",
            "smp=4 isolated=2 dedicated=2",
            "smp=2 dedicated=2",
            "smp=4 isolated=3-1",
            "smp=2 smp=3",
            "smp=2 dedicated=1,",
            "smp=probe isolated=1",
        ] {
            assert!(parse(x.as_bytes()).is_err(), "{x}");
        }
    }
}

/// Static admission: an unbound task may be placed only on a shared PE.
/// The idle context is not a job. Jobs never move after installation.
pub fn admits(role: Role, cpu: usize, pin: Option<usize>, jobs: usize) -> bool {
    if role == Role::Bare || (role == Role::Dedicated && jobs != 0) {
        return false;
    }
    match pin {
        Some(target) => target == cpu,
        None => role == Role::Shared,
    }
}

#[test]
fn affinity() {
    use Role::*;
    assert!(admits(Shared, 1, None, 0));
    assert!(!admits(Isolated, 2, None, 0));
    assert!(admits(Isolated, 2, Some(2), 1));
    assert!(!admits(Isolated, 2, Some(3), 0));
    assert!(admits(Dedicated, 3, Some(3), 0));
    assert!(!admits(Dedicated, 3, None, 0));
    assert!(!admits(Dedicated, 3, Some(3), 1));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job<'a> {
    pub cpu: usize,
    pub local: usize,
    pub path: &'a [u8],
}
pub const JOBS: usize = crate::ipc::IPC_MAX_TASKS;
pub fn jobs<'a>(plan: &Plan, args: &'a [u8]) -> Result<[Option<Job<'a>>; JOBS], &'static str> {
    let mut list = [None; JOBS];
    let mut used = [0; MAX_CPUS];
    for (i, s) in args
        .split(|b| b.is_ascii_whitespace() || *b == 0)
        .filter_map(|s| s.strip_prefix(b"job="))
        .enumerate()
    {
        let [digit, b':', b'/', ..] = s else {
            return Err("expected job=CPU:/path");
        };
        let cpu = number(core::slice::from_ref(digit))?;
        if i >= JOBS
            || cpu == 0
            || cpu >= plan.count
            || used[cpu] >= 2
            || !admits(plan.roles[cpu], cpu, Some(cpu), used[cpu])
        {
            return Err("invalid job placement");
        }
        let path = &s[2..];
        if path.len() > 255 || path.len() == 1 {
            return Err("invalid job path");
        }
        used[cpu] += 1;
        list[i] = Some(Job {
            cpu,
            local: used[cpu],
            path,
        });
    }
    Ok(list)
}
#[test]
fn placements() {
    let plan = parse(b"smp=4 isolated=2 dedicated=3").unwrap();
    let list = jobs(&plan, b"job=2:/a job=3:/b job=2:/c").unwrap();
    assert_eq!(
        list[2],
        Some(Job {
            cpu: 2,
            local: 2,
            path: b"/c"
        })
    );
    for args in [
        "job=0:/x",
        "job=4:/x",
        "job=1:x",
        "job=3:/a job=3:/b",
        "job=2:/a job=2:/b job=2:/c",
        "job=1:/a job=1:/b job=2:/c job=2:/d job=3:/e",
    ] {
        assert!(jobs(&plan, args.as_bytes()).is_err())
    }
}

/// Bare payloads never enter the scheduled job directory.
pub fn bare_jobs<'a>(
    plan: &Plan,
    args: &'a [u8],
) -> Result<[Option<&'a [u8]>; MAX_CPUS], &'static str> {
    let mut list = [None; MAX_CPUS];
    for s in args
        .split(|b| b.is_ascii_whitespace() || *b == 0)
        .filter_map(|s| s.strip_prefix(b"barejob="))
    {
        let [digit, b':', b'/', _, ..] = s else {
            return Err("expected barejob=CPU:/path");
        };
        let cpu = number(core::slice::from_ref(digit))?;
        if cpu == 0
            || cpu >= plan.count
            || plan.roles[cpu] != Role::Bare
            || s.len() > 257
            || list[cpu].is_some()
        {
            return Err("invalid bare placement");
        }
        list[cpu] = Some(&s[2..]);
    }
    Ok(list)
}
#[test]
fn bare_placement() {
    let args = b"smp=8 isolated=2 dedicated=3 bare=4-5,7 barejob=7:/sbin/rt";
    let p = parse(args).unwrap();
    assert_eq!(p.roles[4], Role::Bare);
    assert_eq!(bare_jobs(&p, args).unwrap()[7], Some(&b"/sbin/rt"[..]));
    assert!(!admits(Role::Bare, 7, Some(7), 0));
    assert!(jobs(&p, b"job=7:/x").is_err());
}
#[test]
fn bare_rejects_conflicts() {
    for s in [
        "smp=2 bare=0",
        "smp=2 bare=2",
        "smp=3 bare=1 bare=2",
        "smp=2 bare=1 isolated=1",
        "smp=2 dedicated=1 bare=1",
        "smp=2 barejob=1:/x",
        "smp=2 bare=1 barejob=1:/x barejob=1:/y",
        "smp=2 bare=1 barejob=1:/",
        "smp=2 bare=1 barejob=8:/a",
        "smp=probe bare=1",
    ] {
        assert!(parse(s.as_bytes()).is_err(), "{s}");
    }
}

pub fn bare_locks(plan: &Plan, args: &[u8]) -> Result<[bool; MAX_CPUS], &'static str> {
    let jobs = bare_jobs(plan, args)?;
    let mut locked = [false; MAX_CPUS];
    for word in args.split(|b| b.is_ascii_whitespace() || *b == 0) {
        if word == b"barelock" {
            return Err("missing barelock CPU");
        }
        if let Some(value) = word.strip_prefix(b"barelock=") {
            for id in value.split(|&v| v == b',') {
                let cpu = number(id)?;
                if cpu >= plan.count || jobs[cpu].is_none() || locked[cpu] {
                    return Err("invalid barelock placement");
                }
                locked[cpu] = true;
            }
        }
    }
    Ok(locked)
}
#[test]
fn locks_require_unique_boot_payloads() {
    let args = b"smp=4 bare=2-3 barejob=3:/sbin/foo barelock=3";
    assert!(bare_locks(&parse(args).unwrap(), args).unwrap()[3]);
    for x in [
        "smp=2 barelock=1",
        "smp=2 bare=1 barelock=1",
        "smp=2 bare=1 barejob=1:/x barelock=1,1",
        "smp=2 bare=1 barejob=1:/x barelock=8",
        "smp=2 barelock",
    ] {
        assert!(parse(x.as_bytes()).is_err())
    }
}
