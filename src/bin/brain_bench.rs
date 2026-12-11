//! Benchmark the phase 1 neural engine.
//!
//! The benchmark builds a network at the phase-1 full-simulation target
//! (10,000 neurons / 500,000 synapses by default), runs a warm-up, then times
//! steps including Poisson input generation and STDP.
//!
//! These numbers are engineering measurements on the current machine, not a
//! claim about biological realism. Run with `--release`.

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use desktop_fly::{Network, NeuronKind, NeuronParams, Rng, SynapseKind};

#[derive(Clone, Debug)]
struct BenchConfig {
    neurons: usize,
    synapses: usize,
    steps: u64,
    warmup: u64,
    dt_ms: f32,
    seed: u64,
    plasticity: bool,
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            neurons: 10_000,
            synapses: 500_000,
            steps: 500,
            warmup: 100,
            dt_ms: 0.25,
            seed: 7,
            plasticity: true,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("brain-bench: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let Some(config) = parse_args()? else {
        print_help();
        return Ok(());
    };

    println!("Desktop Fly — phase 1 neural benchmark");
    println!("=====================================");
    println!(
        "target: {} neurons, {} synapses, {} steps, dt {} ms, STDP {}\n",
        config.neurons,
        config.synapses,
        config.steps,
        config.dt_ms,
        if config.plasticity { "on" } else { "off" }
    );

    let build_start = Instant::now();
    let mut net = Network::new(config.dt_ms, 16)?;
    net.set_learning_enabled(config.plasticity);

    let inhibitory_count = (config.neurons / 5).max(1).min(config.neurons);
    let excitatory_count = config.neurons - inhibitory_count;
    let inhibitory_group = net.add_group(
        "inhibitory",
        inhibitory_count,
        NeuronKind::Inhibitory,
        NeuronParams::fast_inhibitory(),
    )?;
    let _ = inhibitory_group;
    let _ = net.add_group(
        "excitatory",
        excitatory_count,
        NeuronKind::Excitatory,
        NeuronParams::default(),
    )?;

    let mut rng = Rng::new(config.seed);
    let mut created = 0usize;
    let mut attempts = 0usize;
    while created < config.synapses && attempts < config.synapses.saturating_mul(4) {
        attempts += 1;
        let pre = rng.range_usize(0, config.neurons - 1);
        let post = rng.range_usize(0, config.neurons - 1);
        if pre == post {
            continue;
        }
        let (kind, weight) = if pre < inhibitory_count {
            (SynapseKind::Inhibitory, rng.range_f32(12.0, 36.0))
        } else {
            (SynapseKind::Excitatory, rng.range_f32(3.0, 9.0))
        };
        let delay = rng.range_u16(1, 8);
        net.add_synapse(pre, post, weight, kind, delay)?;
        created += 1;
    }
    net.finalize();
    let build_time = build_start.elapsed();

    println!(
        "built {} synapses in {:.3} s | {:.2} MiB estimated heap",
        net.synapse_count(),
        build_time.as_secs_f64(),
        net.memory_bytes_estimate() as f64 / (1024.0 * 1024.0)
    );
    if net.synapse_count() < config.synapses {
        println!(
            "warning: created {} of {} requested synapses (duplicate pairs are allowed)",
            net.synapse_count(),
            config.synapses
        );
    }

    // Expected number of neurons driven per step for ~3 Hz Poisson drive.
    let drive_count = ((config.neurons as f32 * 3.0 * config.dt_ms / 1000.0).round() as usize)
        .max(1)
        .min(config.neurons);

    for _ in 0..config.warmup {
        drive(&mut net, &mut rng, drive_count)?;
        net.step();
    }

    let mut total_spikes = 0u64;
    let measure_start = Instant::now();
    for _ in 0..config.steps {
        drive(&mut net, &mut rng, drive_count)?;
        let report = net.step();
        total_spikes += report.spikes as u64;
    }
    let elapsed = measure_start.elapsed();

    let seconds = elapsed.as_secs_f64();
    let steps_per_second = config.steps as f64 / seconds;
    let neuron_updates_per_second = steps_per_second * config.neurons as f64;
    let simulated_ms = config.steps as f64 * f64::from(config.dt_ms);
    let realtime_factor = simulated_ms / 1000.0 / seconds;

    println!("\nresults (measurement only; warm-up excluded)");
    println!("-------------------------------------------");
    println!("wall time              {:>12.3} s", seconds);
    println!(
        "time per step          {:>12.3} ms",
        seconds * 1000.0 / config.steps as f64
    );
    println!("steps per second       {:>12.0}", steps_per_second);
    println!("neuron-updates/second  {:>12.0}", neuron_updates_per_second);
    println!(
        "simulated time         {:>12.2} s ({:.2}x real time)",
        simulated_ms / 1000.0,
        realtime_factor
    );
    println!(
        "spikes                 {:>12} ({:.1} per step)",
        total_spikes,
        total_spikes as f64 / config.steps as f64
    );
    println!(
        "firing rate            {:>12.2} Hz (network mean)",
        total_spikes as f64 / config.steps as f64 / config.neurons as f64
            * (1000.0 / f64::from(config.dt_ms))
    );
    println!(
        "simulated synapses     {:>12} ({:.2} per neuron)",
        net.synapse_count(),
        net.synapse_count() as f64 / config.neurons as f64
    );
    println!(
        "memory estimate        {:>12.2} MiB",
        net.memory_bytes_estimate() as f64 / (1024.0 * 1024.0)
    );
    println!(
        "STDP updates           {:>12} ({} potentiation, {} depression, {} clamped)",
        net.learning_stats().total_updates(),
        net.learning_stats().potentiation_updates,
        net.learning_stats().depression_updates,
        net.learning_stats().clamped_updates
    );

    Ok(())
}

fn drive(net: &mut Network, rng: &mut Rng, count: usize) -> Result<(), Box<dyn Error>> {
    let neurons = net.neurons();
    for _ in 0..count {
        let neuron = rng.range_usize(0, neurons - 1);
        // A receptor-style pulse (decays with tau_syn) rather than a one-step
        // current, so driven neurons actually reach threshold.
        net.add_input_pulse(neuron, 120.0)?;
    }
    Ok(())
}

fn parse_args() -> Result<Option<BenchConfig>, Box<dyn Error>> {
    let mut config = BenchConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--neurons" => {
                config.neurons = args.next().ok_or("--neurons needs a value")?.parse()?;
                if config.neurons < 2 {
                    return Err("--neurons must be at least 2".into());
                }
            }
            "--synapses" => {
                config.synapses = args.next().ok_or("--synapses needs a value")?.parse()?
            }
            "--steps" => {
                config.steps = args.next().ok_or("--steps needs a value")?.parse()?;
                if config.steps == 0 {
                    return Err("--steps must be positive".into());
                }
            }
            "--warmup" => config.warmup = args.next().ok_or("--warmup needs a value")?.parse()?,
            "--dt" => config.dt_ms = args.next().ok_or("--dt needs a value")?.parse()?,
            "--seed" => config.seed = args.next().ok_or("--seed needs a value")?.parse()?,
            "--no-plasticity" => config.plasticity = false,
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(
        "Desktop Fly — phase 1 neural benchmark\n\
         \n\
         Usage: brain-bench [OPTIONS]\n\
         \n\
         Options:\n\
           --neurons <N>       neuron count (default 10000)\n\
           --synapses <N>      target synapse count (default 500000)\n\
           --steps <N>         measured steps (default 500)\n\
           --warmup <N>        warm-up steps (default 100)\n\
           --dt <MS>           timestep (default 0.25)\n\
           --seed <INT>        RNG seed (default 7)\n\
           --no-plasticity     measure without STDP\n\
           -h, --help          show this help\n\
         \n\
         Run with --release for representative numbers."
    );
}
