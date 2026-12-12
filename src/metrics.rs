use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

pub const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Metrics {
    pub cpu: Option<u8>,
    pub ram: Option<u8>,
    pub gpu: Option<u8>,
    pub disk: Option<(u64, u64)>,
    pub network: Option<(u64, u64)>,
}

pub fn start() -> Receiver<Metrics> {
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut sampler = platform::Sampler::default();
        while sender.send(sampler.sample()).is_ok() {
            thread::sleep(INTERVAL);
        }
    });
    receiver
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn percent(used: u64, total: u64) -> Option<u8> {
    (total > 0).then(|| (100.0 * used.min(total) as f64 / total as f64).round() as u8)
}

#[cfg(any(target_os = "linux", windows))]
fn cpu_usage(previous: &mut Option<(u64, u64)>, (total, idle): (u64, u64)) -> Option<u8> {
    let (previous_total, previous_idle) = previous.replace((total, idle))?;
    let elapsed = total.checked_sub(previous_total)?;
    percent(
        elapsed.saturating_sub(idle.saturating_sub(previous_idle)),
        elapsed,
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let output = command.args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod throughput {
    use std::collections::HashMap;
    use std::time::Instant;

    pub type Counters = HashMap<String, (u64, u64)>;

    #[derive(Default)]
    pub struct Sampler(Option<(Instant, Counters)>);

    impl Sampler {
        pub fn rate(&mut self, counters: Option<Counters>) -> Option<(u64, u64)> {
            self.rate_at(Instant::now(), counters)
        }

        fn rate_at(&mut self, now: Instant, counters: Option<Counters>) -> Option<(u64, u64)> {
            let (then, previous) =
                std::mem::replace(&mut self.0, counters.map(|counters| (now, counters)))?;
            let elapsed = now.duration_since(then).as_secs_f64();
            let (_, current) = self.0.as_ref()?;
            let mut rates = None;
            for (name, &(received, sent)) in current {
                let Some(&(old_received, old_sent)) = previous.get(name) else {
                    continue;
                };
                let Some((received, sent)) = received
                    .checked_sub(old_received)
                    .zip(sent.checked_sub(old_sent))
                else {
                    continue;
                };
                let (total_received, total_sent) = rates.get_or_insert((0_u64, 0_u64));
                *total_received = total_received.saturating_add(received);
                *total_sent = total_sent.saturating_add(sent);
            }
            let (received, sent) = rates?;
            (elapsed > 0.0).then(|| {
                (
                    (received as f64 / elapsed).round() as u64,
                    (sent as f64 / elapsed).round() as u64,
                )
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::Duration;

        #[test]
        fn traffic_uses_elapsed_time_and_skips_new_and_reset_interfaces() {
            let mut sampler = Sampler::default();
            let start = Instant::now();
            let counters = |entries: &[(&str, (u64, u64))]| {
                Some(
                    entries
                        .iter()
                        .map(|&(name, counts)| (name.to_owned(), counts))
                        .collect(),
                )
            };
            assert_eq!(
                sampler.rate_at(
                    start,
                    counters(&[("ethernet", (500, 200)), ("wifi", (900, 900))])
                ),
                None
            );
            assert_eq!(
                sampler.rate_at(
                    start + Duration::from_secs(2),
                    counters(&[
                        ("ethernet", (900, 300)),
                        ("wifi", (20, 10)),
                        ("vpn", (5000, 5000))
                    ]),
                ),
                Some((200, 50))
            );
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{command_output, cpu_usage, percent, throughput, Metrics};
    use std::fs;
    use std::path::Path;

    #[derive(Default)]
    pub struct Sampler {
        previous_cpu: Option<(u64, u64)>,
        network: throughput::Sampler,
        disk: throughput::Sampler,
    }

    impl Sampler {
        pub fn sample(&mut self) -> Metrics {
            let cpu = fs::read_to_string("/proc/stat")
                .ok()
                .and_then(|stat| cpu_times(&stat))
                .and_then(|times| cpu_usage(&mut self.previous_cpu, times));
            Metrics {
                cpu,
                ram: fs::read_to_string("/proc/meminfo")
                    .ok()
                    .and_then(|info| ram_usage(&info)),
                gpu: gpu_usage(),
                disk: self.disk.rate(disk_counters()),
                network: self.network.rate(network_counters()),
            }
        }
    }

    fn cpu_times(stat: &str) -> Option<(u64, u64)> {
        let mut fields = stat.lines().next()?.split_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        // Guest time is already included in user and nice.
        let times: Vec<u64> = fields
            .take(8)
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        let idle = times.get(3)? + times.get(4).copied().unwrap_or_default();
        Some((times.iter().sum(), idle))
    }

    fn ram_usage(info: &str) -> Option<u8> {
        let field = |label| {
            info.lines().find_map(|line| {
                line.strip_prefix(label)?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
        };
        let total = field("MemTotal:")?;
        percent(total.saturating_sub(field("MemAvailable:")?), total)
    }

    fn entries(path: impl AsRef<Path>) -> impl Iterator<Item = std::path::PathBuf> {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
    }

    fn read_number<T: std::str::FromStr>(path: impl AsRef<Path>) -> Option<T> {
        fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    fn disk_counters() -> Option<throughput::Counters> {
        let stats = fs::read_to_string("/proc/diskstats").ok()?;
        Some(
            stats
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split_whitespace();
                    let name = fields.nth(2)?;
                    // Use hardware-backed whole devices to avoid counting partitions or stacked volumes twice.
                    if !Path::new("/sys/block").join(name).join("device").exists() {
                        return None;
                    }
                    let read = fields.nth(2)?.parse::<u64>().ok()?;
                    let written = fields.nth(3)?.parse::<u64>().ok()?;
                    // Linux reports these counters in 512-byte sectors.
                    Some((
                        name.to_owned(),
                        (read.checked_mul(512)?, written.checked_mul(512)?),
                    ))
                })
                .collect(),
        )
    }

    fn network_counters() -> Option<throughput::Counters> {
        let stats = fs::read_to_string("/proc/net/dev").ok()?;
        Some(
            stats
                .lines()
                .skip(2)
                .filter_map(|line| {
                    let (name, fields) = line.rsplit_once(':')?;
                    let name = name.trim();
                    if name == "lo" {
                        return None;
                    }
                    let mut fields = fields.split_whitespace();
                    let received = fields.next()?.parse().ok()?;
                    let sent = fields.nth(7)?.parse().ok()?;
                    Some((name.to_owned(), (received, sent)))
                })
                .collect(),
        )
    }

    fn gpu_usage() -> Option<u8> {
        let drm = entries("/sys/class/drm")
            .filter_map(|path| read_number::<u8>(path.join("device/gpu_busy_percent")))
            .filter(|value| *value <= 100)
            .max();
        drm.or_else(|| {
            command_output(
                "nvidia-smi",
                &[
                    "--query-gpu=utilization.gpu",
                    "--format=csv,noheader,nounits",
                ],
            )?
            .lines()
            .filter_map(|line| line.trim().parse::<u8>().ok())
            .filter(|value| *value <= 100)
            .max()
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn cpu_totals_exclude_guest_time_and_count_io_wait_as_idle() {
            assert_eq!(cpu_times("cpu 10 2 3 40 5 6 7 8 9 10"), Some((81, 45)));
        }

        #[test]
        fn ram_usage_counts_reclaimable_memory_as_available() {
            let info = "MemTotal: 1000 kB\nMemFree: 100 kB\nMemAvailable: 450 kB";
            assert_eq!(ram_usage(info), Some(55));
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::{command_output, cpu_usage, throughput, Metrics};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetRawCounterValue,
        PdhOpenQueryW, PDH_HCOUNTER, PDH_HQUERY, PDH_RAW_COUNTER,
    };

    struct DiskQuery(PDH_HQUERY);

    impl DiskQuery {
        fn open() -> Option<Self> {
            let mut query = null_mut();
            // Null selects the real-time data source. PDH writes the query handle on success.
            (unsafe { PdhOpenQueryW(null(), 0, &mut query) } == 0).then(|| Self(query))
        }

        fn add_counter(&self, path: &str) -> Option<PDH_HCOUNTER> {
            let path: Vec<_> = path.encode_utf16().chain([0]).collect();
            let mut counter = null_mut();
            // The path is NUL-terminated and the counter belongs to this query.
            (unsafe { PdhAddEnglishCounterW(self.0, path.as_ptr(), 0, &mut counter) } == 0)
                .then_some(counter)
        }
    }

    impl Drop for DiskQuery {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.0) };
        }
    }

    fn disk_counters() -> Option<throughput::Counters> {
        let query = DiskQuery::open()?;
        let read = query.add_counter(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec")?;
        let written = query.add_counter(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec")?;
        if unsafe { PdhCollectQueryData(query.0) } != 0 {
            return None;
        }
        let raw_value = |counter| {
            let mut raw = PDH_RAW_COUNTER::default();
            let status = unsafe { PdhGetRawCounterValue(counter, null_mut(), &mut raw) };
            // PDH marks valid data and new data with status 0 and 1.
            if status == 0 && matches!(raw.CStatus, 0 | 1) {
                u64::try_from(raw.FirstValue).ok()
            } else {
                None
            }
        };
        Some([("total".into(), (raw_value(read)?, raw_value(written)?))].into())
    }

    #[derive(Default)]
    pub struct Sampler {
        previous_cpu: Option<(u64, u64)>,
        network: throughput::Sampler,
        disk: throughput::Sampler,
    }

    impl Sampler {
        pub fn sample(&mut self) -> Metrics {
            let mut metrics = Metrics {
                cpu: cpu_times().and_then(|times| cpu_usage(&mut self.previous_cpu, times)),
                ram: ram_usage(),
                ..Metrics::default()
            };
            let script = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$gpu = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -match '^pid_\d+_' } |
    Group-Object -Property { $_.Name -replace '^pid_\d+_', '' } |
    ForEach-Object { ($_.Group | Measure-Object -Property UtilizationPercentage -Sum).Sum } |
    Measure-Object -Maximum
if ($gpu.Count) { 'gpu=' + [int][Math]::Min(100, $gpu.Maximum) }
foreach ($adapter in [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces()) {
    if ($adapter.NetworkInterfaceType -eq 'Loopback' -or $adapter.OperationalStatus -ne 'Up') {
        continue
    }
    try {
        $stats = $adapter.GetIPStatistics()
        'net=' + $stats.BytesReceived + ',' + $stats.BytesSent + ',' + $adapter.Id
    } catch {
        # The adapter can disappear between enumeration and reading its counters.
    }
}
"#;
            let output = command_output(
                "powershell.exe",
                &["-NoProfile", "-NonInteractive", "-Command", script],
            )
            .unwrap_or_default();
            let mut counters = throughput::Counters::new();
            for (key, value) in output
                .lines()
                .filter_map(|line| line.trim().split_once('='))
            {
                match key {
                    "gpu" => metrics.gpu = usage(value),
                    "net" => {
                        let mut fields = value.splitn(3, ',');
                        if let (Some(received), Some(sent), Some(name)) = (
                            fields.next().and_then(|value| value.parse().ok()),
                            fields.next().and_then(|value| value.parse().ok()),
                            fields.next(),
                        ) {
                            counters.insert(name.to_owned(), (received, sent));
                        }
                    }
                    _ => {}
                }
            }
            metrics.network = self.network.rate(Some(counters));
            metrics.disk = self.disk.rate(disk_counters());
            metrics
        }
    }

    fn cpu_times() -> Option<(u64, u64)> {
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // Each pointer refers to an initialized, writable FILETIME.
        let success = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        (success != 0).then(|| (ticks(kernel) + ticks(user), ticks(idle)))
    }

    fn ram_usage() -> Option<u8> {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..MEMORYSTATUSEX::default()
        };
        // The structure is writable and its size is supplied in dwLength.
        let success = unsafe { GlobalMemoryStatusEx(&mut status) };
        (success != 0).then_some(status.dwMemoryLoad as u8)
    }

    fn usage(value: &str) -> Option<u8> {
        value.parse().ok().filter(|value| *value <= 100)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{command_output, throughput, Metrics};

    #[derive(Default)]
    pub struct Sampler {
        network: throughput::Sampler,
        disk: throughput::Sampler,
    }

    impl Sampler {
        pub fn sample(&mut self) -> Metrics {
            let mut metrics = Metrics::default();
            if let Some(top) = command_output("/usr/bin/top", &["-l", "2", "-s", "1", "-n", "0"]) {
                for line in top.lines() {
                    if let Some(cpu) = line.strip_prefix("CPU usage: ") {
                        metrics.cpu = cpu
                            .split(", ")
                            .last()
                            .and_then(|idle| idle.strip_suffix("% idle"))
                            .and_then(|idle| idle.parse::<f64>().ok())
                            .map(|idle| (100.0 - idle).clamp(0.0, 100.0).round() as u8);
                    }
                    if let Some(ram) = line.strip_prefix("PhysMem: ") {
                        let used = ram.split_whitespace().next().and_then(memory_size);
                        let free = ram.split_whitespace().rev().nth(1).and_then(memory_size);
                        metrics.ram = used
                            .zip(free)
                            .and_then(|(used, free)| super::percent(used, used + free));
                    }
                }
            }
            metrics.gpu =
                command_output("/usr/sbin/ioreg", &["-r", "-c", "IOAccelerator", "-d", "1"])
                    .and_then(|gpu| {
                        gpu.split("\"Device Utilization %\"=")
                            .skip(1)
                            .filter_map(|field| {
                                field
                                    .split(|c: char| !c.is_ascii_digit())
                                    .next()?
                                    .parse::<u8>()
                                    .ok()
                            })
                            .filter(|value| *value <= 100)
                            .max()
                    });
            metrics.disk = self.disk.rate(disk_counters());
            metrics.network = self.network.rate(network_counters());
            metrics
        }
    }

    fn disk_counters() -> Option<throughput::Counters> {
        let output = command_output(
            "/usr/sbin/ioreg",
            &["-r", "-c", "IOBlockStorageDriver", "-d", "1", "-w", "0"],
        )?;
        let mut device = None;
        Some(
            output
                .lines()
                .filter_map(|line| {
                    if line.contains("+-o ") {
                        device = line
                            .split_once(", id ")
                            .and_then(|(_, tail)| tail.split(',').next());
                    }
                    let (_, stats) = line.split_once("\"Statistics\" = {")?;
                    let value = |key| {
                        let (_, tail) = stats.split_once(key)?;
                        let field = tail.split([',', '}']).next()?;
                        if let Some(hex) = field.strip_prefix("0x") {
                            u64::from_str_radix(hex, 16).ok()
                        } else {
                            field.parse().ok()
                        }
                    };
                    Some((
                        device?.to_owned(),
                        (value("\"Bytes (Read)\"=")?, value("\"Bytes (Write)\"=")?),
                    ))
                })
                .collect(),
        )
    }

    fn network_counters() -> Option<throughput::Counters> {
        let output = command_output("/usr/sbin/netstat", &["-ibn"])?;
        Some(
            output
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split_whitespace();
                    let name = fields.next()?.trim_end_matches('*');
                    // Use link rows only. Address rows repeat the interface totals.
                    if name == "lo0" || !fields.nth(1)?.starts_with("<Link#") {
                        return None;
                    }
                    // The address column may be blank for tunnel interfaces.
                    let mut counters = fields.rev();
                    let sent = counters.nth(1)?.parse().ok()?;
                    let received = counters.nth(2)?.parse().ok()?;
                    Some((name.to_owned(), (received, sent)))
                })
                .collect(),
        )
    }

    fn memory_size(field: &str) -> Option<u64> {
        let (number, unit) = field.split_at(field.len().checked_sub(1)?);
        let scale = match unit {
            "K" => 1024,
            "M" => 1024 * 1024,
            "G" => 1024 * 1024 * 1024,
            "T" => 1024_u64.pow(4),
            _ => return None,
        };
        Some((number.parse::<f64>().ok()? * scale as f64).round() as u64)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    #[derive(Default)]
    pub struct Sampler;

    impl Sampler {
        pub fn sample(&mut self) -> super::Metrics {
            super::Metrics::default()
        }
    }
}
