//! Full-application profiler and long-run soak test for Desktop Fly.
//!
//! Phase 8 asks for profiling of the *whole* application, not only the neural
//! engine, plus long-running stability checks. This binary does both:
//!
//! * default mode runs the closed-loop organism and reports whole-step
//!   throughput and a phase-by-phase breakdown (survival modulation, world
//!   sampling, receptor injection, network step, motor readout, body, collision,
//!   feeding, regrowth, survival update, and memory),
//! * `--soak` runs one or more seeds for a long duration and checks invariants
//!   (finite state, bounded hunger/energy/gut/memory/food, non-collapsed weights)
//!   every `--check-every` steps.
//!
//! The phase breakdown replicates the public `Organism::step` sequence with
//! timers around each stage. The private rest reward is only a scalar update, so
//! it is not timed separately; the whole-step number remains the authoritative
//! figure.
//!
//! Run with `--release` for representative numbers.

use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use desktop_fly::organism::decode_motor;
use desktop_fly::{
    build_organism, load_from_bytes, load_organism, save_organism, save_to_bytes, Organism,
    OrganismConfig, Rng,
};

#[derive(Clone, Debug)]
struct Config {
    neurons: usize,
    seconds: f64,
    warmup_seconds: f64,
    seed: u64,
    soak: bool,
    seeds: u64,
    check_every: u64,
    phase_repeats: u64,
    save_path: Option<std::path::PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            neurons: 1_000,
            seconds: 10.0,
            warmup_seconds: 1.0,
            seed: 42,
            soak: false,
            seeds: 1,
            check_every: 4_000,
            phase_repeats: 3,
            save_path: None,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fly-profile: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let Some(config) = parse_args()? else {
        print_help();
        return Ok(());
    };
    if config.soak {
        soak(&config)
    } else {
        profile(&config)
    }
}

// -------------------------------------------------------------------------
// Profile mode
// -------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
struct PhaseTimes {
    modulation: Duration,
    sample: Duration,
    senses: Duration,
    recall: Duration,
    background: Duration,
    network: Duration,
    readout: Duration,
    body: Duration,
    collision: Duration,
    feed: Duration,
    regrowth: Duration,
    survival: Duration,
    memory: Duration,
}

impl PhaseTimes {
    fn total(self) -> Duration {
        self.modulation
            + self.sample
            + self.senses
            + self.recall
            + self.background
            + self.network
            + self.readout
            + self.body
            + self.collision
            + self.feed
            + self.regrowth
            + self.survival
            + self.memory
    }

    fn rows(self) -> [(&'static str, Duration); 13] {
        [
            ("survival modulation", self.modulation),
            ("world sample", self.sample),
            ("receptor injection", self.senses),
            ("memory recall", self.recall),
            ("background drive", self.background),
            ("network step", self.network),
            ("motor readout", self.readout),
            ("body integration", self.body),
            ("collision resolve", self.collision),
            ("feeding", self.feed),
            ("food regrowth", self.regrowth),
            ("survival update", self.survival),
            ("memory update", self.memory),
        ]
    }
}

fn profile(config: &Config) -> Result<(), Box<dyn Error>> {
    let sim_dt = 0.25_f64 / 1000.0;
    let steps = seconds_to_steps(config.seconds, sim_dt);
    let warmup_steps = seconds_to_steps(config.warmup_seconds, sim_dt);

    println!("Desktop Fly — phase 8 full-application profile");
    println!("==============================================");
    println!(
        "{} neurons | {} measured steps ({:.1} s sim) | warm-up {} steps | seed {}\n",
        config.neurons, steps, config.seconds, warmup_steps, config.seed
    );

    let build_start = Instant::now();
    let mut organism_config = OrganismConfig::new(config.neurons);
    organism_config.seed = config.seed;
    let mut organism = build_organism(&organism_config)?;
    let build_time = build_start.elapsed();
    let mut rng = Rng::new(config.seed);

    println!(
        "build                  {:>10.3} ms | {} neurons, {} synapses | {:.2} MiB heap estimate",
        build_time.as_secs_f64() * 1000.0,
        organism.neurons(),
        organism.synapses(),
        organism.network.memory_bytes_estimate() as f64 / (1024.0 * 1024.0)
    );

    for _ in 0..warmup_steps {
        organism.step(&mut rng)?;
    }

    // Whole-organism throughput: the authoritative end-to-end number.
    let mut spikes = 0u64;
    let mut collisions = 0u64;
    let mut meals = 0u64;
    let mut reward = 0.0f64;
    let start = Instant::now();
    for _ in 0..steps {
        organism.step(&mut rng)?;
        spikes += organism.network.last_spikes().len() as u64;
        collisions += u64::from(organism.last_collision);
        meals += u64::from(organism.last_food_consumed > 0.0);
        reward += f64::from(organism.last_reward);
    }
    let whole = start.elapsed();
    let steps_per_second = steps as f64 / whole.as_secs_f64();
    let realtime_factor = (steps as f64 * sim_dt) / whole.as_secs_f64();
    let spikes_per_neuron_hz = if config.neurons > 0 && config.seconds > 0.0 {
        spikes as f64 / (config.neurons as f64 * config.seconds)
    } else {
        0.0
    };

    println!("\nwhole organism step (authoritative)");
    println!("-----------------------------------");
    println!("wall time              {:>12.3} s", whole.as_secs_f64());
    println!(
        "time per step          {:>12.2} us",
        whole.as_secs_f64() * 1e6 / steps as f64
    );
    println!("steps per second       {:>12.0}", steps_per_second);
    println!(
        "simulated time         {:>12.2} s ({:.1}x real time)",
        steps as f64 * sim_dt,
        realtime_factor
    );
    println!(
        "spikes                 {:>12} ({:.2} Hz mean/neuron)",
        spikes, spikes_per_neuron_hz
    );
    println!(
        "collisions / meals     {:>12} / {} | reward applied {:.4}",
        collisions, meals, reward
    );

    // Phase breakdown. This runs the same public sequence with timers. Several
    // passes are run and the fastest whole pass is reported, because a transient
    // slowdown in one window would otherwise skew several phases at once.
    let phases = best_phases(&mut organism, &mut rng, steps, config.phase_repeats)?;
    let total = phases.total();
    println!(
        "\nphase breakdown (fastest of {} timed passes; whole step is authoritative)",
        config.phase_repeats
    );
    println!("-------------------------------------------------");
    println!(
        "{:<24} {:>12} {:>14} {:>10}",
        "phase", "total (ms)", "per step (us)", "share"
    );
    let rows = {
        let mut rows = phases.rows();
        rows.sort_by_key(|row| std::cmp::Reverse(row.1));
        rows
    };
    for (name, duration) in rows {
        let share = if total.as_secs_f64() > 0.0 {
            duration.as_secs_f64() / total.as_secs_f64() * 100.0
        } else {
            0.0
        };
        println!(
            "{:<24} {:>12.3} {:>14.2} {:>9.1}%",
            name,
            duration.as_secs_f64() * 1000.0,
            duration.as_secs_f64() * 1e6 / steps as f64,
            share
        );
    }
    println!(
        "{:<24} {:>12.3} {:>14.2} {:>9.1}%",
        "sum of phases",
        total.as_secs_f64() * 1000.0,
        total.as_secs_f64() * 1e6 / steps as f64,
        if total.as_secs_f64() > 0.0 {
            100.0
        } else {
            0.0
        }
    );

    // Save / load cost and size.
    save_load_report(&organism, &rng, config)?;

    Ok(())
}

fn best_phases(
    organism: &mut Organism,
    rng: &mut Rng,
    steps: u64,
    repeats: u64,
) -> Result<PhaseTimes, Box<dyn Error>> {
    let mut best = PhaseTimes::default();
    let mut best_total = Duration::MAX;
    for _ in 0..repeats.max(1) {
        let times = time_phases(organism, rng, steps)?;
        let total = times.total();
        if total < best_total {
            best_total = total;
            best = times;
        }
    }
    Ok(best)
}

fn time_phases(
    organism: &mut Organism,
    rng: &mut Rng,
    steps: u64,
) -> Result<PhaseTimes, Box<dyn Error>> {
    let mut times = PhaseTimes::default();
    let dt_ms = organism.network.dt_ms();
    let dt_s = dt_ms / 1000.0;

    for _ in 0..steps {
        let t = Instant::now();
        let modulation = organism.survival.modulation();
        times.modulation += t.elapsed();

        let t = Instant::now();
        let frame = organism
            .world
            .sample(organism.body.position(), organism.body.heading);
        times.sample += t.elapsed();

        let t = Instant::now();
        organism.apply_senses(&modulation.apply(frame))?;
        times.senses += t.elapsed();

        let t = Instant::now();
        organism.apply_memory_recall()?;
        times.recall += t.elapsed();

        let t = Instant::now();
        organism.apply_background(rng, modulation.background_gain)?;
        times.background += t.elapsed();

        let t = Instant::now();
        organism.network.step();
        times.network += t.elapsed();

        let t = Instant::now();
        organism
            .readout
            .update(organism.network.last_spikes(), &organism.motors, dt_ms);
        let drive = decode_motor(organism.readout.rates(), &organism.config.motor);
        times.readout += t.elapsed();

        let t = Instant::now();
        organism.body.step(drive, dt_s);
        times.body += t.elapsed();

        let t = Instant::now();
        if let Some(position) = organism.world.resolve(organism.body.position()) {
            organism.body.x = position[0];
            organism.body.y = position[1];
            organism.body.speed *= 0.25;
            organism.body.turn_rate *= 0.5;
        }
        times.collision += t.elapsed();

        let t = Instant::now();
        organism.try_feed(dt_s);
        times.feed += t.elapsed();

        let t = Instant::now();
        organism.world.step(dt_s);
        times.regrowth += t.elapsed();

        let t = Instant::now();
        organism.survival.update(dt_s, 0.5);
        times.survival += t.elapsed();

        let t = Instant::now();
        organism.memory.update(dt_s, organism.survival.resting);
        times.memory += t.elapsed();
    }
    Ok(times)
}

fn save_load_report(organism: &Organism, rng: &Rng, config: &Config) -> Result<(), Box<dyn Error>> {
    let encode_start = Instant::now();
    let bytes = save_to_bytes(organism, rng);
    let encode_time = encode_start.elapsed();

    let decode_start = Instant::now();
    let _ = load_from_bytes(&bytes)?;
    let decode_time = decode_start.elapsed();

    println!("\npersistence");
    println!("-----------");
    println!("save size              {:>12} bytes", bytes.len());
    println!(
        "encode (in memory)     {:>12.3} ms",
        encode_time.as_secs_f64() * 1000.0
    );
    println!(
        "decode + rebuild       {:>12.3} ms",
        decode_time.as_secs_f64() * 1000.0
    );

    let path = config
        .save_path
        .clone()
        .unwrap_or_else(|| default_temp_path("fly-profile"));
    let write_start = Instant::now();
    save_organism(&path, organism, rng)?;
    let write_time = write_start.elapsed();
    let read_start = Instant::now();
    let _ = load_organism(&path)?;
    let read_time = read_start.elapsed();
    println!(
        "atomic write to disk   {:>12.3} ms ({})",
        write_time.as_secs_f64() * 1000.0,
        path.display()
    );
    println!(
        "load from disk         {:>12.3} ms",
        read_time.as_secs_f64() * 1000.0
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(backup_path(&path));
    let _ = std::fs::remove_file(temp_path(&path));
    Ok(())
}

fn default_temp_path(prefix: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}.dfly", std::process::id()))
}

fn backup_path(path: &std::path::Path) -> std::path::PathBuf {
    with_suffix(path, ".bak")
}

fn temp_path(path: &std::path::Path) -> std::path::PathBuf {
    with_suffix(path, ".tmp")
}

fn with_suffix(path: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    std::path::PathBuf::from(name)
}

// -------------------------------------------------------------------------
// Soak mode
// -------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct SeedReport {
    seed: u64,
    steps: u64,
    wall_s: f64,
    steps_per_second: f64,
    spikes: u64,
    mean_weight: f32,
    weight_ratio: f64,
    heap_mib: f64,
    failures: Vec<String>,
}

fn soak(config: &Config) -> Result<(), Box<dyn Error>> {
    let sim_dt = 0.25_f64 / 1000.0;
    let steps = seconds_to_steps(config.seconds, sim_dt);

    println!("Desktop Fly — phase 8 long-run soak");
    println!("===================================");
    println!(
        "{} neurons | {} seed(s) | {:.1} s each | check every {} steps | dt {:.3} ms\n",
        config.neurons,
        config.seeds,
        config.seconds,
        config.check_every,
        sim_dt * 1000.0
    );

    let overall_start = Instant::now();
    let mut reports = Vec::new();
    for seed in 0..config.seeds {
        reports.push(soak_seed(seed, config, steps)?);
    }
    let overall = overall_start.elapsed();

    println!(
        "{:<6} {:>10} {:>9} {:>12} {:>9} {:>9} {:>8} {:>8} {:>8}",
        "seed", "steps", "wall s", "steps/s", "spikes", "w mean", "drift", "heap MiB", "verdict"
    );
    println!("{}", "-".repeat(96));
    for report in &reports {
        let verdict = if report.failures.is_empty() {
            "pass"
        } else {
            "FAIL"
        };
        println!(
            "{:<6} {:>10} {:>9.2} {:>12.0} {:>9} {:>9.3} {:>7.1}% {:>8.2} {:>8}",
            report.seed,
            report.steps,
            report.wall_s,
            report.steps_per_second,
            report.spikes,
            report.mean_weight,
            (report.weight_ratio - 1.0) * 100.0,
            report.heap_mib,
            verdict
        );
        for failure in &report.failures {
            println!("  ! seed {}: {failure}", report.seed);
        }
    }

    let failed = reports.iter().filter(|r| !r.failures.is_empty()).count();
    let total_failures: usize = reports.iter().map(|r| r.failures.len()).sum();
    println!("\nsummary");
    println!("-------");
    println!(
        "runs               {}/{} passed",
        reports.len() - failed,
        reports.len()
    );
    println!("invariant failures {total_failures}");
    println!("wall time          {:.2} s", overall.as_secs_f64());
    println!(
        "heap estimate      {:.2} MiB per run (budget 1024 MiB)",
        reports.first().map(|r| r.heap_mib).unwrap_or(0.0)
    );

    if failed > 0 {
        println!("\nresult: FAIL");
        return Err(format!("{failed} of {} soak runs failed", reports.len()).into());
    }
    println!("\nresult: PASS");
    Ok(())
}

fn soak_seed(seed: u64, config: &Config, steps: u64) -> Result<SeedReport, Box<dyn Error>> {
    let mut organism_config = OrganismConfig::new(config.neurons);
    organism_config.seed = seed;
    let mut organism = build_organism(&organism_config)?;
    let mut rng = Rng::new(seed);
    let initial_weight = organism.network.weight_stats().mean;

    let mut spikes = 0u64;
    let mut failures = Vec::new();
    let start = Instant::now();
    for step in 0..steps {
        organism.step(&mut rng)?;
        spikes += organism.network.last_spikes().len() as u64;
        if step % config.check_every == 0 {
            if let Err(reason) = check_invariants(&organism) {
                failures.push(format!("step {step}: {reason}"));
                break;
            }
        }
        if failures.len() >= 8 {
            break;
        }
    }
    let wall = start.elapsed();

    let final_weight = organism.network.weight_stats().mean;
    let weight_ratio = if initial_weight > 0.0 {
        f64::from(final_weight / initial_weight)
    } else {
        1.0
    };
    if !final_weight.is_finite() {
        failures.push("final mean weight is not finite".to_string());
    } else if !(0.1..=10.0).contains(&weight_ratio) {
        failures.push(format!(
            "mean weight drifted by {:+.1}% (outside 0.1x..10x)",
            (weight_ratio - 1.0) * 100.0
        ));
    }

    Ok(SeedReport {
        seed,
        steps,
        wall_s: wall.as_secs_f64(),
        steps_per_second: steps as f64 / wall.as_secs_f64(),
        spikes,
        mean_weight: final_weight,
        weight_ratio,
        heap_mib: organism.network.memory_bytes_estimate() as f64 / (1024.0 * 1024.0),
        failures,
    })
}

fn check_invariants(organism: &Organism) -> Result<(), String> {
    let body = &organism.body;
    if !body.x.is_finite()
        || !body.y.is_finite()
        || !body.heading.is_finite()
        || !body.speed.is_finite()
        || !body.turn_rate.is_finite()
    {
        return Err(format!(
            "non-finite body state ({}, {}, {}, {}, {})",
            body.x, body.y, body.heading, body.speed, body.turn_rate
        ));
    }
    if body.speed < -1e-3 {
        return Err(format!("negative speed {:.3}", body.speed));
    }

    let survival = &organism.survival;
    if !survival.hunger.is_finite() || !(0.0..=1.0).contains(&survival.hunger) {
        return Err(format!("hunger out of range: {}", survival.hunger));
    }
    if !survival.energy.is_finite() || !(0.0..=1.0).contains(&survival.energy) {
        return Err(format!("energy out of range: {}", survival.energy));
    }
    let max_gut = survival.config().max_gut;
    if !survival.gut.is_finite() || survival.gut < 0.0 || survival.gut > max_gut + 1e-3 {
        return Err(format!(
            "gut out of range: {} (max {max_gut})",
            survival.gut
        ));
    }

    let memory = organism.memory.snapshot();
    let max_strength = organism.memory.config().max_strength;
    if !memory.strength.is_finite()
        || memory.strength < 0.0
        || memory.strength > max_strength + 1e-3
    {
        return Err(format!(
            "memory strength out of range: {} (max {max_strength})",
            memory.strength
        ));
    }
    if !memory.position[0].is_finite() || !memory.position[1].is_finite() {
        return Err("memory position is not finite".to_string());
    }

    let world = organism.world.snapshot();
    let capacities = &organism.world.config().food;
    for (index, &amount) in world.food_amounts.iter().enumerate() {
        let capacity = capacities
            .get(index)
            .map(|source| source.max_amount)
            .unwrap_or(f32::INFINITY);
        if !amount.is_finite() || amount < 0.0 || amount > capacity + 1e-3 {
            return Err(format!(
                "food source {index} amount out of range: {amount} (capacity {capacity})"
            ));
        }
    }

    let network = organism.network.snapshot();
    if !network.reward_trace.is_finite() || network.reward_trace < 0.0 {
        return Err(format!(
            "reward trace out of range: {}",
            network.reward_trace
        ));
    }
    if !network.time_ms.is_finite() || network.time_ms < 0.0 {
        return Err(format!("network time out of range: {}", network.time_ms));
    }
    if let Some(index) = network.v.iter().position(|value| !value.is_finite()) {
        return Err(format!("non-finite membrane potential at neuron {index}"));
    }
    if let Some(index) = network.i_syn.iter().position(|value| !value.is_finite()) {
        return Err(format!("non-finite synaptic current at neuron {index}"));
    }
    if let Some(index) = network
        .pre_trace
        .iter()
        .position(|value| !value.is_finite() || *value < 0.0)
    {
        return Err(format!("invalid presynaptic trace at neuron {index}"));
    }
    Ok(())
}

// -------------------------------------------------------------------------
// CLI
// -------------------------------------------------------------------------

fn seconds_to_steps(seconds: f64, sim_dt: f64) -> u64 {
    ((seconds / sim_dt).round() as u64).max(1)
}

fn parse_args() -> Result<Option<Config>, Box<dyn Error>> {
    let mut config = Config::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--neurons" => {
                config.neurons = args.next().ok_or("--neurons needs a value")?.parse()?;
                if config.neurons < 20 {
                    return Err("--neurons must be at least 20".into());
                }
            }
            "--seconds" => {
                config.seconds = args.next().ok_or("--seconds needs a value")?.parse()?;
                if !config.seconds.is_finite() || config.seconds <= 0.0 {
                    return Err("--seconds must be positive".into());
                }
            }
            "--warmup" => {
                config.warmup_seconds = args.next().ok_or("--warmup needs a value")?.parse()?;
                if !config.warmup_seconds.is_finite() || config.warmup_seconds < 0.0 {
                    return Err("--warmup must be finite and non-negative".into());
                }
            }
            "--seed" => config.seed = args.next().ok_or("--seed needs a value")?.parse()?,
            "--soak" => config.soak = true,
            "--seeds" => {
                config.seeds = args.next().ok_or("--seeds needs a value")?.parse()?;
                if config.seeds == 0 {
                    return Err("--seeds must be positive".into());
                }
            }
            "--check-every" => {
                config.check_every = args.next().ok_or("--check-every needs a value")?.parse()?;
                if config.check_every == 0 {
                    return Err("--check-every must be positive".into());
                }
            }
            "--phase-repeats" => {
                config.phase_repeats = args
                    .next()
                    .ok_or("--phase-repeats needs a value")?
                    .parse()?;
                if config.phase_repeats == 0 {
                    return Err("--phase-repeats must be positive".into());
                }
            }
            "--save-path" => {
                config.save_path = Some(std::path::PathBuf::from(
                    args.next().ok_or("--save-path needs a value")?,
                ));
            }
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(
        "Desktop Fly — phase 8 full-application profiler and soak test\n\
         \n\
         Usage: fly-profile [OPTIONS]\n\
         \n\
         Profile mode (default):\n\
           --neurons <N>       organism size (default 1000)\n\
           --seconds <S>       measured simulated seconds (default 10)\n\
           --warmup <S>        warm-up simulated seconds (default 1)\n\
           --seed <INT>        RNG seed (default 42)\n\
           --phase-repeats <N> timed phase passes, fastest reported (default 3)\n\
           --save-path <PATH>  save file used for disk timing (default temp)\n\
         \n\
         Soak mode:\n\
           --soak              run invariant-checked long runs\n\
           --seeds <N>         number of seeds, 0..N-1 (default 1)\n\
           --check-every <N>   invariant check interval in steps (default 4000)\n\
         \n\
         General:\n\
           -h, --help          show this help\n\
         \n\
         Profile mode reports whole-organism throughput, a phase-by-phase\n\
         breakdown, and save/load size and timing. Soak mode runs for --seconds\n\
         per seed and fails on non-finite state, out-of-range hunger/energy/gut/\n\
         memory/food, or collapsed/exploded mean weight.\n\
         \n\
         Run with --release for representative numbers."
    );
}
