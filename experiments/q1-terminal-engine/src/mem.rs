//! Best-effort process memory readings for the bounded measurement bins.

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessMemory {
    pub working_set: u64,
    pub private_bytes: u64,
}

pub fn process_memory() -> ProcessMemory {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb);
        if ok != 0 {
            ProcessMemory {
                working_set: counters.WorkingSetSize as u64,
                private_bytes: counters.PagefileUsage as u64,
            }
        } else {
            ProcessMemory::default()
        }
    }
    #[cfg(not(windows))]
    {
        let page = 4096u64;
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let mut fields = statm.split_whitespace();
        let _size = fields.next();
        let resident = fields
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
            * page;
        let private = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines().find_map(|l| {
                    l.strip_prefix("VmRSS:")
                        .and_then(|v| v.split_whitespace().next())
                        .and_then(|v| v.parse::<u64>().ok())
                })
            })
            .map(|kb| kb * 1024)
            .unwrap_or(resident);
        ProcessMemory {
            working_set: resident,
            private_bytes: private,
        }
    }
}

pub fn format_mib(bytes: u64) -> String {
    format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
}
