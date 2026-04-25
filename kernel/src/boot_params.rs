//! Parse `name=value` bootargs (ASCII, space-separated). Stage 0: only `mode=` is interpreted.

/// Kernel runtime mode selected from DTB `/chosen/bootargs`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum BootMode {
    Regular = 0,
    TestTimer = 1,
    TestScheduler = 2,
    TestIpc = 3,
    /// Deliberate unmapped VA load after boot — validates EL1 abort diagnostics (`mmu-a` smoke).
    TestMmuFault = 4,
    /// `rt-1-metrics-and-claims`: 10k idle + 10k yield-storm microsleep harness (summary + histogram).
    TestHardRealtimeSmoke = 5,
    /// Pi 5 acceptance ladder: 100k idle + 100k yield-storm (verdict on `rpi5` only).
    TestHardRealtime = 6,
    /// IPC handoff latency (100k on Pi, 2k on QEMU smoke).
    TestHardRealtimeIpc = 7,
    /// RT-3: timer IRQ delivery + wake-to-thread (`rtos/meetings/rt-3-irq-latency`).
    TestIrqLatency = 8,
    /// Stage-1B per-aspace `TTBR0` + user-window copy/fault (`rtos/meetings/mmu-b` / `docs/stage-1b-aspace.md`).
    TestMmuB = 9,
}

/// Outcome of parsing bootargs (for UART diagnostics + tests).
pub struct BootArgsParse {
    mode: BootMode,
    diagnostic: Option<&'static str>,
}

impl BootArgsParse {
    pub fn mode(&self) -> BootMode {
        self.mode
    }

    pub fn diagnostic(&self) -> Option<&'static str> {
        self.diagnostic
    }
}

fn is_ascii_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

fn trim_bytes(mut s: &[u8]) -> &[u8] {
    while let Some((&f, r)) = s.split_first() {
        if is_ascii_space(f) {
            s = r;
        } else {
            break;
        }
    }
    while let Some((&l, r)) = s.split_last() {
        if is_ascii_space(l) {
            s = r;
        } else {
            break;
        }
    }
    s
}

fn trim_nul(s: &[u8]) -> &[u8] {
    s.split(|&b| b == 0).next().unwrap_or(&[])
}

fn is_ascii_alnum_hyphen(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Parse `input` (typically from FDT `bootargs`, not necessarily NUL-terminated). Only `mode=` is
/// interpreted; other tokens (e.g. QEMU’s `console=…` with commas) are ignored. Duplicate `mode=`
/// forces [`BootMode::Regular`].
pub fn parse_boot_mode_from_bootargs(input: &[u8]) -> BootArgsParse {
    let input = trim_bytes(input);
    if input.is_empty() {
        return BootArgsParse {
            mode: BootMode::Regular,
            diagnostic: None,
        };
    }

    let mut mode_seen = false;
    let mut chosen: Option<BootMode> = None;
    let mut diag: Option<&'static str> = None;

    let mut i = 0usize;
    while i < input.len() {
        while i < input.len() && is_ascii_space(input[i]) {
            i += 1;
        }
        if i >= input.len() {
            break;
        }
        let start = i;
        while i < input.len() && !is_ascii_space(input[i]) {
            i += 1;
        }
        let tok = trim_bytes(&input[start..i]);
        if tok.is_empty() {
            continue;
        }
        let Some(eq) = tok.iter().position(|&c| c == b'=') else {
            if diag.is_none() {
                diag = Some("bootargs: skipped token without '='\n");
            }
            continue;
        };
        let name = trim_bytes(trim_nul(&tok[..eq]));
        let value = trim_bytes(trim_nul(&tok[eq + 1..]));
        if name.is_empty() || value.is_empty() {
            if diag.is_none() {
                diag = Some("bootargs: skipped empty name or value\n");
            }
            continue;
        }

        if name == b"mode" {
            if !value.iter().all(|&b| is_ascii_alnum_hyphen(b)) {
                return BootArgsParse {
                    mode: BootMode::Regular,
                    diagnostic: Some("bootargs: bad mode= value\n"),
                };
            }
            if mode_seen {
                return BootArgsParse {
                    mode: BootMode::Regular,
                    diagnostic: Some("bootargs: duplicate mode=\n"),
                };
            }
            mode_seen = true;
            chosen = Some(match value {
                b"regular" => BootMode::Regular,
                b"test-timer" => BootMode::TestTimer,
                b"test-scheduler" => BootMode::TestScheduler,
                b"test-ipc" => BootMode::TestIpc,
                b"test-mmu-fault" => BootMode::TestMmuFault,
                b"test-hard-realtime-smoke" => BootMode::TestHardRealtimeSmoke,
                b"test-hard-realtime" => BootMode::TestHardRealtime,
                b"test-hard-realtime-ipc" => BootMode::TestHardRealtimeIpc,
                b"test-irq-latency" => BootMode::TestIrqLatency,
                b"test-mmu-b" => BootMode::TestMmuB,
                _ => {
                    diag = Some("bootargs: unknown mode value\n");
                    BootMode::Regular
                }
            });
        }
    }

    BootArgsParse {
        mode: chosen.unwrap_or(BootMode::Regular),
        diagnostic: diag,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty() {
        let p = parse_boot_mode_from_bootargs(b"");
        assert_eq!(p.mode(), BootMode::Regular);
        assert!(p.diagnostic().is_none());
    }

    #[test]
    fn mode_regular() {
        let p = parse_boot_mode_from_bootargs(b"mode=regular");
        assert_eq!(p.mode(), BootMode::Regular);
    }

    #[test]
    fn mode_test_timer() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-timer");
        assert_eq!(p.mode(), BootMode::TestTimer);
    }

    #[test]
    fn mode_test_scheduler() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-scheduler");
        assert_eq!(p.mode(), BootMode::TestScheduler);
    }

    #[test]
    fn mode_test_ipc() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-ipc");
        assert_eq!(p.mode(), BootMode::TestIpc);
    }

    #[test]
    fn mode_test_mmu_fault() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-mmu-fault");
        assert_eq!(p.mode(), BootMode::TestMmuFault);
    }

    #[test]
    fn mode_test_mmu_b() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-mmu-b");
        assert_eq!(p.mode(), BootMode::TestMmuB);
        assert_eq!(BootMode::TestMmuB as u8, 9);
    }

    #[test]
    fn mode_test_hard_realtime_smoke() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-hard-realtime-smoke");
        assert_eq!(p.mode(), BootMode::TestHardRealtimeSmoke);
    }

    #[test]
    fn mode_test_hard_realtime() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-hard-realtime");
        assert_eq!(p.mode(), BootMode::TestHardRealtime);
    }

    #[test]
    fn mode_test_hard_realtime_ipc() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-hard-realtime-ipc");
        assert_eq!(p.mode(), BootMode::TestHardRealtimeIpc);
    }

    #[test]
    fn mode_test_irq_latency() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-irq-latency");
        assert_eq!(p.mode(), BootMode::TestIrqLatency);
        assert_eq!(BootMode::TestIrqLatency as u8, 8);
    }

    #[test]
    fn unknown_mode_value() {
        let p = parse_boot_mode_from_bootargs(b"mode=heretic");
        assert_eq!(p.mode(), BootMode::Regular);
        assert!(p.diagnostic().is_some());
    }

    #[test]
    fn malformed_no_equals() {
        let p = parse_boot_mode_from_bootargs(b"nope");
        assert_eq!(p.mode(), BootMode::Regular);
        assert!(p.diagnostic().unwrap().contains("without '='"));
    }

    #[test]
    fn duplicate_mode() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-timer mode=test-scheduler");
        assert_eq!(p.mode(), BootMode::Regular);
        assert!(p.diagnostic().unwrap().contains("duplicate"));
    }

    #[test]
    fn unknown_key_still_finds_mode() {
        let p = parse_boot_mode_from_bootargs(b"console=ttyAMA0,115200 mode=test-scheduler");
        assert_eq!(p.mode(), BootMode::TestScheduler);
        assert!(p.diagnostic().is_none());
    }

    #[test]
    fn multiple_tokens() {
        let p = parse_boot_mode_from_bootargs(b"  mode=test-timer  ");
        assert_eq!(p.mode(), BootMode::TestTimer);
    }

    #[test]
    fn mode_value_with_nul_suffix() {
        let p = parse_boot_mode_from_bootargs(b"mode=test-scheduler\0");
        assert_eq!(p.mode(), BootMode::TestScheduler);
    }
}
