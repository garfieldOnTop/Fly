//! Multi-seed stability sweep for the phase-2 cortical circuit.
//!
//! Runs the same circuit under several deterministic seeds and reports firing
//! rates, active fraction, and weight drift. A run fails if the circuit goes
//! silent, becomes hyperactive, loses most of its active neurons, or its mean
//! weight collapses/explodes. This is a measurement tool, not a learning
//! benchmark.
//!
//! Example:
//!
//! ```text
//! cargo run --release --bin brain-stability -- --seeds 10 --duration 60
//! cargo run --release --bin brain-stability -- --neurons 10000 --seeds 3 --duration 60
//! ```

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use desktop_fly::circuit::{build_circuit, CircuitConfig};
use desktop_fly::monitoring::{group_snapshots, weight_summary, ActivityTrace};
use desktop_fly::Rng;

/// A group firing above this is treated as hyperactive.
const MAX_GROUP_RATE_HZ: f64 = 80.0;
/// A network below this mean rate is treated as silent.
const MIN_MEAN_RATE_HZ: f64 = 0.10;
/// A network above this mean rate is treated as hyperactive.
const MAX_MEAN_RATE_HZ: f64 = 40.0;

#[derive(Clone, Debug)]
struct StabilityConfig {
    neurons: usize,
    seeds: u64,
    duration_s: f64,
    dt_ms: f32,
    plasticity: bool,
    bin_ms: f64,
}

impl Default for StabilityConfig {
    fn default() -> Self {
        Self {
            neurons: 1_000,
            seeds: 10,
            duration_s: 60.0,
            dt_ms: 0.25,
            plasticity: true,
            bin_ms: 1_000.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Stable,
    Silent,
    Hyperactive,
    Inactive,
    WeightCollapse,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Silent => "SILENT",
            Self::Hyperactive => "HYPER",
            Self::Inactive => "INACTIVE",
            Self::WeightCollapse => "WEIGHT",
        }
    }
}

#[derive(Clone, Debug)]
struct SeedResult {
    seed: u64,
    mean_rate_hz: f64,
    late_rate_hz: f64,
    group_rates_hz: Vec<f64>,
    active_fraction: f64,
    mean_weight: f32,
    weight_ratio: f64,
    verdict: Verdict,
    heap_mib: f64,
    steps_per_second: f64,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("brain-stability: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let Some(config) = parse_args()? else {
        print_help();
        return Ok(());
    };

    let steps = ((config.duration_s * 1000.0) / f64::from(config.dt_ms)).round() as u64;
    let bins = config.duration_s.ceil() as usize;

    println!("Desktop Fly — phase 2 multi-seed stability sweep");
    println!("================================================");
    println!(
        "{} neurons | {} seeds | {:.1} s each | dt {:.3} ms | STDP {} | periodic 2 s stimulus every 10 s\n",
        config.neurons,
        config.seeds,
        config.duration_s,
        config.dt_ms,
        if config.plasticity { "on" } else { "off" }
    );

    let wall_start = Instant::now();
    let mut results = Vec::with_capacity(config.seeds as usize);
    for seed in 0..config.seeds {
        results.push(run_seed(seed, &config, steps, bins)?);
    }
    let wall_time = wall_start.elapsed();

    println!(
        "{:<6} {:>9} {:>8} {:>9} {:>9} {:>9} {:>8} {:>8} {:>9} {:>10} {:>8}",
        "seed",
        "mean Hz",
        "late Hz",
        "sensory",
        "local",
        "inhib",
        "active",
        "w mean",
        "drift",
        "steps/s",
        "verdict"
    );
    println!("{}", "-".repeat(110));
    for result in &results {
        println!(
            "{:<6} {:>9.2} {:>8.2} {:>9.2} {:>9.2} {:>9.2} {:>8} {:>8.2} {:>8.2}% {:>10.0} {:>8}",
            result.seed,
            result.mean_rate_hz,
            result.late_rate_hz,
            result.group_rates_hz[0],
            result.group_rates_hz[1],
            result.group_rates_hz[2],
            format!("{:.1}%", result.active_fraction * 100.0),
            result.mean_weight,
            (result.weight_ratio - 1.0) * 100.0,
            result.steps_per_second,
            result.verdict.label()
        );
    }

    let stable = results
        .iter()
        .filter(|r| r.verdict == Verdict::Stable)
        .count();
    let rates: Vec<f64> = results.iter().map(|r| r.mean_rate_hz).collect();
    let late_rates: Vec<f64> = results.iter().map(|r| r.late_rate_hz).collect();
    let weights: Vec<f64> = results.iter().map(|r| r.weight_ratio).collect();
    let active: Vec<f64> = results.iter().map(|r| r.active_fraction).collect();
    let min_rate = rates.iter().copied().fold(f64::INFINITY, f64::min);
    let max_rate = rates.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min_late = late_rates.iter().copied().fold(f64::INFINITY, f64::min);
    let max_late = late_rates.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min_weight = weights.iter().copied().fold(f64::INFINITY, f64::min);
    let max_weight = weights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min_active = active.iter().copied().fold(f64::INFINITY, f64::min);
    let max_active = active.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let heap = results.first().map(|r| r.heap_mib).unwrap_or(0.0);

    println!("\nsummary");
    println!("-------");
    println!("stable runs        {stable}/{}", config.seeds);
    println!("mean rate range    {min_rate:.2}..{max_rate:.2} Hz");
    println!("last-quarter rate  {min_late:.2}..{max_late:.2} Hz");
    println!(
        "active fraction    {:.1}%..{:.1}%",
        min_active * 100.0,
        max_active * 100.0
    );
    println!(
        "weight drift       {:+.1}%..{:+.1}%",
        (min_weight - 1.0) * 100.0,
        (max_weight - 1.0) * 100.0
    );
    println!("heap estimate      {heap:.2} MiB (per run)");
    println!("wall time          {:.2} s", wall_time.as_secs_f64());
    println!(
        "criteria           mean and last-quarter {MIN_MEAN_RATE_HZ}..{MAX_MEAN_RATE_HZ} Hz, group <= {MAX_GROUP_RATE_HZ} Hz, active >= 10%, |weight drift| <= 50%, plasticity can be off for a control"
    );

    if stable != config.seeds as usize {
        println!("\nresult: FAIL");
        return Err(format!(
            "{} of {} seeds were unstable",
            config.seeds as usize - stable,
            config.seeds
        )
        .into());
    }
    println!("\nresult: PASS");
    Ok(())
}

fn run_seed(
    seed: u64,
    config: &StabilityConfig,
    steps: u64,
    bins: usize,
) -> Result<SeedResult, Box<dyn Error>> {
    let mut circuit = build_circuit(&CircuitConfig {
        neurons: config.neurons,
        dt_ms: config.dt_ms,
        seed,
        plasticity: config.plasticity,
    })?;
    let initial = weight_summary(&circuit.network);
    let mut rng = Rng::new(seed ^ 0xA5A5_5A5A_C3C3_3C3C);
    let mut trace = ActivityTrace::new(&circuit.network, config.bin_ms, bins);
    let mut total_spikes = 0u64;

    let start = Instant::now();
    for _ in 0..steps {
        let stimulated = periodic_stimulus(circuit.network.time_ms());
        circuit.drive(&mut rng, stimulated)?;
        let report = circuit.network.step();
        total_spikes += report.spikes as u64;
        trace.record(&circuit.network, report.time_ms);
    }
    let elapsed = start.elapsed();

    let snapshots = group_snapshots(&circuit.network, config.duration_s);
    let final_weights = weight_summary(&circuit.network);
    let active: usize = snapshots.iter().map(|s| s.active_neurons).sum();
    let active_fraction = active as f64 / circuit.neurons() as f64;
    let mean_rate_hz = total_spikes as f64 / (circuit.neurons() as f64 * config.duration_s);
    let group_rates_hz = snapshots.iter().map(|s| s.rate_hz).collect::<Vec<_>>();
    let weight_ratio = if initial.mean > 0.0 {
        f64::from(final_weights.mean / initial.mean)
    } else {
        1.0
    };
    let max_group_rate = group_rates_hz.iter().copied().fold(0.0, f64::max);

    // A run can have a healthy mean and still go silent near the end. Check the
    // final quarter separately so late failure is visible.
    let late_bins = (trace.bins() / 4).max(1);
    let late_spikes: u64 = (trace.bins() - late_bins..trace.bins())
        .map(|bin| trace.total_bin(bin))
        .sum();
    let late_seconds = late_bins as f64 * trace.bin_ms() / 1000.0;
    let late_rate_hz = late_spikes as f64 / (circuit.neurons() as f64 * late_seconds);

    let verdict = if mean_rate_hz < MIN_MEAN_RATE_HZ || late_rate_hz < MIN_MEAN_RATE_HZ {
        Verdict::Silent
    } else if mean_rate_hz > MAX_MEAN_RATE_HZ
        || late_rate_hz > MAX_MEAN_RATE_HZ
        || max_group_rate > MAX_GROUP_RATE_HZ
    {
        Verdict::Hyperactive
    } else if active_fraction < 0.10 {
        Verdict::Inactive
    } else if !(0.5..=1.5).contains(&weight_ratio) {
        Verdict::WeightCollapse
    } else {
        Verdict::Stable
    };

    Ok(SeedResult {
        seed,
        mean_rate_hz,
        late_rate_hz,
        group_rates_hz,
        active_fraction,
        mean_weight: final_weights.mean,
        weight_ratio,
        verdict,
        heap_mib: circuit.network.memory_bytes_estimate() as f64 / (1024.0 * 1024.0),
        steps_per_second: steps as f64 / elapsed.as_secs_f64(),
    })
}

fn periodic_stimulus(time_ms: f64) -> bool {
    // High sensory drive for the first 2 s of every 10 s block.
    time_ms % 10_000.0 < 2_000.0
}

fn parse_args() -> Result<Option<StabilityConfig>, Box<dyn Error>> {
    let mut config = StabilityConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--neurons" => {
                config.neurons = args.next().ok_or("--neurons needs a value")?.parse()?;
            }
            "--seeds" => {
                config.seeds = args.next().ok_or("--seeds needs a value")?.parse()?;
                if config.seeds == 0 {
                    return Err("--seeds must be positive".into());
                }
            }
            "--duration" => {
                let value = args.next().ok_or("--duration needs a value in seconds")?;
                config.duration_s = value.parse()?;
                if !config.duration_s.is_finite() || config.duration_s <= 0.0 {
                    return Err("--duration must be positive".into());
                }
            }
            "--dt" => {
                config.dt_ms = args
                    .next()
                    .ok_or("--dt needs a value in milliseconds")?
                    .parse()?;
            }
            "--bin-ms" => {
                config.bin_ms = args.next().ok_or("--bin-ms needs a value")?.parse()?;
            }
            "--no-plasticity" => config.plasticity = false,
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(concat!(
        "Desktop Fly — phase 2 multi-seed stability sweep\n",
        "\n",
        "Usage: brain-stability [OPTIONS]\n",
        "\n",
        "Options:\n",
        "  --neurons <N>     circuit size (default 1000)\n",
        "  --seeds <N>       number of seeds, starting at 0 (default 10)\n",
        "  --duration <S>    simulated seconds per seed (default 60)\n",
        "  --dt <MS>         timestep (default 0.25)\n",
        "  --bin-ms <MS>     activity bin width for the trace (default 1000)\n",
        "  --no-plasticity   control run without STDP\n",
        "  -h, --help        show this help\n",
        "\n",
        "Passes when mean and last-quarter rates are not silent or hyperactive,\n",
        "at least 10% of neurons stay active, and mean weight stays within 50%\n",
        "of its initial value."
    ));
}
