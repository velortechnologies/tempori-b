//! Static QEMU virt policy. Dense Aff0 IDs; CPU0 owns housekeeping.
pub const MAX_CPUS: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Shared,
    Isolated,
    Dedicated,
}
impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Isolated => "isolated",
            Self::Dedicated => "dedicated",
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
    let mut seen = [false; 3];
    for word in args.split(|b| b.is_ascii_whitespace() || *b == 0) {
        let Some(i) = word.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = match &word[..i] {
            b"smp" => 0,
            b"isolated" => 1,
            b"dedicated" => 2,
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
                } else {
                    Role::Dedicated
                };
            }
        }
    }
    if p.roles[p.count..].iter().any(|r| *r != Role::Shared) {
        return Err("role outside active CPUs");
    }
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
    if role == Role::Dedicated && jobs != 0 {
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
