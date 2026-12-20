//! One sample of externally attributed PIDs. Never infer ownership from process names.

const MAX_PIDS: usize = 32;

fn parse_pids(args: &[String]) -> Result<Vec<i32>, (i32, &'static str)> {
    if args.is_empty() || args.len() > MAX_PIDS {
        return Err((2, "usage"));
    }
    let mut pids = Vec::with_capacity(args.len());
    for raw in args {
        if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err((2, "invalid pid"));
        }
        let pid = raw.parse::<i32>().map_err(|_| (2, "invalid pid"))?;
        if pid <= 0 {
            return Err((2, "invalid pid"));
        }
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    Ok(pids)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::io;

    const RUSAGE_INFO_V4: i32 = 4;
    const CLOCK_MONOTONIC_RAW: i32 = 4;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct RusageInfoV4 {
        pub ri_uuid: [u8; 16],
        pub ri_user_time: u64,
        pub ri_system_time: u64,
        pub ri_pkg_idle_wkups: u64,
        pub ri_interrupt_wkups: u64,
        pub ri_pageins: u64,
        pub ri_wired_size: u64,
        pub ri_resident_size: u64,
        pub ri_phys_footprint: u64,
        pub ri_proc_start_abstime: u64,
        pub ri_proc_exit_abstime: u64,
        pub ri_child_user_time: u64,
        pub ri_child_system_time: u64,
        pub ri_child_pkg_idle_wkups: u64,
        pub ri_child_interrupt_wkups: u64,
        pub ri_child_pageins: u64,
        pub ri_child_elapsed_abstime: u64,
        pub ri_diskio_bytesread: u64,
        pub ri_diskio_byteswritten: u64,
        pub ri_cpu_time_qos_default: u64,
        pub ri_cpu_time_qos_maintenance: u64,
        pub ri_cpu_time_qos_background: u64,
        pub ri_cpu_time_qos_utility: u64,
        pub ri_cpu_time_qos_legacy: u64,
        pub ri_cpu_time_qos_user_initiated: u64,
        pub ri_cpu_time_qos_user_interactive: u64,
        pub ri_billed_system_time: u64,
        pub ri_serviced_system_time: u64,
        pub ri_logical_writes: u64,
        pub ri_lifetime_max_phys_footprint: u64,
        pub ri_instructions: u64,
        pub ri_cycles: u64,
        pub ri_billed_energy: u64,
        pub ri_serviced_energy: u64,
        pub ri_interval_max_phys_footprint: u64,
        pub ri_runnable_time: u64,
    }

    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut c_void) -> i32;
        fn clock_gettime_nsec_np(clock_id: i32) -> u64;
    }

    pub struct Sample {
        pub monotonic_ns: u64,
        pub sample_span_ns: u64,
        pub attributed_footprint_bytes: u64,
        pub processes: Vec<(i32, RusageInfoV4)>,
    }

    pub fn sample_pids(pids: &[i32]) -> Result<Sample, String> {
        let mut processes = Vec::with_capacity(pids.len());
        let mut total = 0u64;
        let start = unsafe { clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) };
        for &pid in pids {
            let mut usage = std::mem::MaybeUninit::<RusageInfoV4>::zeroed();
            let rc = unsafe {
                proc_pid_rusage(pid, RUSAGE_INFO_V4, usage.as_mut_ptr().cast::<c_void>())
            };
            if rc != 0 {
                return Err(format!(
                    "incomplete process sample: {}",
                    io::Error::last_os_error()
                ));
            }
            let info = unsafe { usage.assume_init() };
            total += info.ri_phys_footprint;
            processes.push((pid, info));
        }
        let end = unsafe { clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) };
        Ok(Sample {
            monotonic_ns: start,
            sample_span_ns: end.saturating_sub(start),
            attributed_footprint_bytes: total,
            processes,
        })
    }

    pub fn format_sample_json(sample: &Sample) -> String {
        let mut out = format!(
            "{{\"monotonic_ns\":{},\"sample_span_ns\":{},\"attributed_footprint_bytes\":{},\"processes\":[",
            sample.monotonic_ns, sample.sample_span_ns, sample.attributed_footprint_bytes
        );
        for (idx, (pid, usage)) in sample.processes.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"pid\":{pid},\"start_abstime\":{},\"footprint_bytes\":{},\"user_cpu_abstime\":{},\"system_cpu_abstime\":{},\"package_idle_wakeups\":{}}}",
                usage.ri_proc_start_abstime,
                usage.ri_phys_footprint,
                usage.ri_user_time,
                usage.ri_system_time,
                usage.ri_pkg_idle_wkups
            ));
        }
        out.push_str("]}");
        out
    }
}

fn main() {
    let mut all_args = std::env::args();
    let program = all_args
        .next()
        .unwrap_or_else(|| "macos-resource-sample".to_string());
    let args: Vec<String> = all_args.collect();
    let pids = match parse_pids(&args) {
        Ok(pids) => pids,
        Err((code, "usage")) => {
            eprintln!("usage: {program} host_pid [attributed_helper_pid ...] (up to {MAX_PIDS})");
            std::process::exit(code);
        }
        Err((code, message)) => {
            eprintln!("{message}");
            std::process::exit(code);
        }
    };

    #[cfg(target_os = "macos")]
    match macos::sample_pids(&pids) {
        Ok(sample) => println!("{}", macos::format_sample_json(&sample)),
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = pids;
        eprintln!("macOS resource sampling requires macOS.");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pids_deduplicates_and_rejects_invalid_values() {
        let deduped = parse_pids(&["42".into(), "7".into(), "42".into()]).unwrap();
        assert_eq!(deduped, vec![42, 7]);

        assert!(parse_pids(&[]).is_err());
        let too_many: Vec<String> = (1..=33).map(|n| n.to_string()).collect();
        assert!(parse_pids(&too_many).is_err());

        for invalid in ["", "0", "-1", "+1", " 1", "1 ", "abc", "2147483648"] {
            assert_eq!(parse_pids(&[invalid.into()]), Err((2, "invalid pid")));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_sampler_matches_struct_size_and_never_returns_partial_samples() {
        assert_eq!(std::mem::size_of::<macos::RusageInfoV4>(), 296);

        let current = std::process::id() as i32;
        let pids = parse_pids(&[current.to_string(), current.to_string()]).unwrap();
        let sample = macos::sample_pids(&pids).unwrap();
        assert_eq!(sample.processes.len(), 1);
        assert_eq!(
            sample.attributed_footprint_bytes,
            sample.processes[0].1.ri_phys_footprint
        );
        assert!(sample.attributed_footprint_bytes > 0);
        assert!(sample.processes[0].1.ri_proc_start_abstime > 0);

        let json = macos::format_sample_json(&sample);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["processes"].as_array().unwrap().len(), 1);
        assert_eq!(
            parsed["attributed_footprint_bytes"],
            parsed["processes"][0]["footprint_bytes"]
        );

        assert!(macos::sample_pids(&[current, i32::MAX]).is_err());
    }
}
