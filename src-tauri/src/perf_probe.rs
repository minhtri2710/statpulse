//! Opt-in host performance probe. Every test is `#[ignore]`d so it never runs in CI.
//!
//! ```text
//! cargo test --release --manifest-path src-tauri/Cargo.toml --lib perf_probe \
//!     -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Env: `PERF_PROBE_SECS` (measured seconds per scenario, default 60).
//! Each run prints one `PERF_JSON {...}` line that `scripts/perf/probe.sh` aggregates.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::{ports, system_extras};

#[derive(Clone, Copy)]
struct Cpu {
    self_s: f64,
    children_s: f64,
}

fn tv(t: libc::timeval) -> f64 {
    t.tv_sec as f64 + t.tv_usec as f64 / 1e6
}

fn usage(who: libc::c_int) -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(who, &mut ru) };
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

fn cpu_now() -> Cpu {
    Cpu {
        self_s: usage(libc::RUSAGE_SELF),
        children_s: usage(libc::RUSAGE_CHILDREN),
    }
}

fn probe_secs() -> u64 {
    std::env::var("PERF_PROBE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60)
}

type Collector = Box<dyn FnMut()>;

struct Job {
    name: &'static str,
    every: Duration,
    next_due: Instant,
    run: Collector,
    samples_ms: Vec<f64>,
}

impl Job {
    fn new(name: &'static str, every_ms: u64, run: Collector) -> Self {
        Job {
            name,
            every: Duration::from_millis(every_ms),
            next_due: Instant::now(),
            run,
            samples_ms: Vec::new(),
        }
    }
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx]
}

fn jobs_for(scenario: &str) -> Vec<Job> {
    let mut jobs: Vec<Job> = Vec::new();
    match scenario {
        "island_collapsed" => {
            jobs.push(Job::new(
                "tray_telemetry_snapshot_no_procs",
                1500,
                Box::new(|| {
                    let _ = crate::tray_telemetry_snapshot(false);
                }),
            ));
            jobs.push(Job::new(
                "collect_pill_extras",
                3500,
                Box::new(|| {
                    let _ = system_extras::collect_pill_extras();
                }),
            ));
        }
        "island_expanded_home" => {
            jobs.push(Job::new(
                "tray_telemetry_snapshot_procs",
                1500,
                Box::new(|| {
                    let _ = crate::tray_telemetry_snapshot(true);
                }),
            ));
            jobs.push(Job::new(
                "collect_system_extras",
                3500,
                Box::new(|| {
                    let _ = system_extras::collect_system_extras();
                }),
            ));
            jobs.push(Job::new(
                "list_listening_ports",
                3500,
                Box::new(|| {
                    let _ = ports::list_listening_ports();
                }),
            ));
        }
        other => panic!("unknown scenario {other}"),
    }
    jobs.push(Job::new(
        "is_camera_or_mic_active",
        6000,
        Box::new(|| {
            let _ = system_extras::is_camera_or_mic_active();
        }),
    ));
    jobs.push(Job::new(
        "collect_devices_snapshot",
        12000,
        Box::new(|| {
            let _ = system_extras::collect_devices_snapshot();
        }),
    ));
    jobs
}

/// Drives `jobs` on a 500 ms scheduler: `warm` seconds unmeasured, then `secs` measured.
fn drive(jobs: &mut [Job], warm: u64, secs: u64) -> (f64, Cpu, Cpu) {
    let tick = Duration::from_millis(500);
    let start = Instant::now();
    let warm_end = start + Duration::from_secs(warm);
    let end = warm_end + Duration::from_secs(secs);
    for job in jobs.iter_mut() {
        job.next_due = start;
    }
    let mut measuring = false;
    let mut c0 = cpu_now();
    let mut t0 = Instant::now();
    let mut next_tick = start;
    loop {
        let now = Instant::now();
        if !measuring && now >= warm_end {
            measuring = true;
            c0 = cpu_now();
            t0 = Instant::now();
            for job in jobs.iter_mut() {
                job.samples_ms.clear();
            }
        }
        if now >= end {
            break;
        }
        for job in jobs.iter_mut() {
            if now >= job.next_due {
                let s = Instant::now();
                (job.run)();
                let ms = s.elapsed().as_secs_f64() * 1000.0;
                if measuring {
                    job.samples_ms.push(ms);
                }
                job.next_due += job.every;
                if job.next_due < Instant::now() {
                    job.next_due = Instant::now() + job.every;
                }
            }
        }
        next_tick += tick;
        let now2 = Instant::now();
        if next_tick > now2 {
            std::thread::sleep(next_tick - now2);
        }
    }
    let c1 = cpu_now();
    let wall = t0.elapsed().as_secs_f64();
    // Allow detached SWR threads and children to finish before the children total is read.
    std::thread::sleep(Duration::from_millis(1500));
    let c2 = cpu_now();
    (
        wall,
        Cpu {
            self_s: c1.self_s - c0.self_s,
            children_s: c2.children_s - c0.children_s,
        },
        c0,
    )
}

fn report(scenario: &str, jobs: &[Job], wall: f64, cpu: Cpu) {
    let total = cpu.self_s + cpu.children_s;
    let mut collectors = BTreeMap::new();
    for job in jobs {
        let mut s = job.samples_ms.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        collectors.insert(
            job.name.to_string(),
            serde_json::json!({
                "calls": s.len(),
                "p50_ms": (pct(&s, 0.5) * 100.0).round() / 100.0,
                "p95_ms": (pct(&s, 0.95) * 100.0).round() / 100.0,
            }),
        );
    }
    let line = serde_json::json!({
        "scenario": scenario,
        "wall_s": (wall * 100.0).round() / 100.0,
        "cpu_self_s": (cpu.self_s * 1000.0).round() / 1000.0,
        "cpu_children_s": (cpu.children_s * 1000.0).round() / 1000.0,
        "cpu_total_s": (total * 1000.0).round() / 1000.0,
        "cpu_pct_one_core": (total / wall * 10000.0).round() / 100.0,
        "collectors": collectors,
    });
    println!("\nPERF_JSON {line}");
}

fn run_scenario(scenario: &str) {
    let mut jobs = jobs_for(scenario);
    let (wall, cpu, _) = drive(&mut jobs, 10, probe_secs());
    report(scenario, &jobs, wall, cpu);
}

#[test]
#[ignore = "opt-in host perf probe"]
fn scenario_island_collapsed() {
    run_scenario("island_collapsed");
}

#[test]
#[ignore = "opt-in host perf probe"]
fn scenario_island_expanded_home() {
    run_scenario("island_expanded_home");
}

/// Each collector alone at its real cadence, caches warm, to rank CPU cost per collector.
#[test]
#[ignore = "opt-in host perf probe"]
fn collector_breakdown() {
    let mut all: Vec<Job> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for job in jobs_for("island_collapsed")
        .into_iter()
        .chain(jobs_for("island_expanded_home"))
    {
        if seen.insert(job.name) {
            all.push(job);
        }
    }
    let mut ranking = Vec::new();
    for job in all {
        let name = job.name;
        let mut jobs = vec![job];
        let (wall, cpu, _) = drive(&mut jobs, 10, probe_secs());
        let total = cpu.self_s + cpu.children_s;
        let mut s = jobs[0].samples_ms.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        ranking.push(serde_json::json!({
            "collector": name,
            "every_ms": jobs[0].every.as_millis() as u64,
            "calls": s.len(),
            "p50_ms": (pct(&s, 0.5) * 100.0).round() / 100.0,
            "p95_ms": (pct(&s, 0.95) * 100.0).round() / 100.0,
            "cpu_self_s": (cpu.self_s * 1000.0).round() / 1000.0,
            "cpu_children_s": (cpu.children_s * 1000.0).round() / 1000.0,
            "cpu_total_s": (total * 1000.0).round() / 1000.0,
            "cpu_pct_one_core": (total / wall * 10000.0).round() / 100.0,
        }));
    }
    println!(
        "\nPERF_JSON {}",
        serde_json::json!({ "breakdown": ranking })
    );
}
