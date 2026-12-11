//! Phase 1 demo: build a 100-neuron spiking network, stimulate its sensory
//! neurons, and inspect the resulting activity in the terminal.
//!
//! This binary is deliberately *not* the fly yet. It exercises the neural
//! substrate only: LIF dynamics, delayed synapses, excitatory/inhibitory
//! balance, and STDP. See `docs/ARCHITECTURE.md` and the README for scope.

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use desktop_fly::{Network, NeuronKind, NeuronParams, RandomProjection, Rng};

const STIM_START_MS: f64 = 500.0;
const STIM_END_MS: f64 = 1500.0;

#[derive(Clone, Debug)]
struct DemoConfig {
    duration_s: f64,
    dt_ms: f32,
    seed: u64,
    plasticity: bool,
    bins: usize,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            duration_s: 2.0,
            dt_ms: 0.25,
            seed: 42,
            plasticity: true,
            bins: 100,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("desktop-fly: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let Some(config) = parse_args()? else {
        print_help();
        return Ok(());
    };

    println!("Desktop Fly — phase 1 neural substrate");
    println!("=====================================");
    println!(
        "100 LIF neurons, sparse delayed synapses, pair-based STDP\n\
         duration {:.2} s | dt {:.3} ms | seed {} | plasticity {}\n",
        config.duration_s,
        config.dt_ms,
        config.seed,
        if config.plasticity { "on" } else { "off" }
    );

    let mut net = build_network(config.dt_ms, config.seed, config.plasticity)?;
    let initial_weights = net.weight_stats();
    let mut rng = Rng::new(config.seed ^ 0xD1B5_4A32_D192_ED03);

    let sensory_group = net
        .group_id("sensory")
        .ok_or("internal error: missing sensory group")?;
    let local_group = net
        .group_id("local")
        .ok_or("internal error: missing local group")?;
    let inhibitory_group = net
        .group_id("inhibitory")
        .ok_or("internal error: missing inhibitory group")?;

    let sensory: Vec<usize> = net
        .group(sensory_group)
        .expect("group exists")
        .range()
        .collect();
    let local: Vec<usize> = net
        .group(local_group)
        .expect("group exists")
        .range()
        .collect();
    let inhibitory: Vec<usize> = net
        .group(inhibitory_group)
        .expect("group exists")
        .range()
        .collect();

    println!(
        "wiring: {} synapses ({:.2} avg outgoing per neuron)",
        net.synapse_count(),
        net.synapse_count() as f64 / net.neurons() as f64
    );
    println!(
        "initial weights: min {:.2} | mean {:.2} | max {:.2} mV\n",
        initial_weights.min, initial_weights.mean, initial_weights.max
    );

    let steps = ((config.duration_s * 1000.0) / f64::from(config.dt_ms)).round() as u64;
    let bins = config.bins.max(1);
    let bin_ms = config.duration_s * 1000.0 / bins as f64;
    let mut spike_bins = vec![0u32; net.neurons() * bins];
    let mut total_spikes = 0u64;

    let mut neuron_group = vec![0usize; net.neurons()];
    for (group_id, group) in net.groups().iter().enumerate() {
        for neuron in group.range() {
            neuron_group[neuron] = group_id;
        }
    }
    let mut stimulus_spikes = vec![0u64; net.groups().len()];
    let mut baseline_spikes = vec![0u64; net.groups().len()];

    let wall_start = Instant::now();
    for _ in 0..steps {
        let time_ms = net.time_ms();
        let stimulated = (STIM_START_MS..STIM_END_MS).contains(&time_ms);

        // Sensory drive: a tonic component plus Poisson "odour/light" kicks.
        // The rate changes in the middle of the run to show that network
        // activity follows input rather than a script. This is input to the
        // neural substrate, not a behavioural decision.
        let sensory_rate_hz = if stimulated { 100.0 } else { 40.0 };
        let kick_probability = sensory_rate_hz * config.dt_ms / 1000.0;
        for &neuron in &sensory {
            net.add_external_current(neuron, 6.0)?;
            if rng.chance(kick_probability) {
                net.add_input_pulse(neuron, 55.0)?;
            }
        }

        // Low-level arousal current keeps the local circuit near threshold.
        // This is a reduced stand-in for ambient sensory/neuromodulatory tone.
        for &neuron in &local {
            net.add_external_current(neuron, 8.0)?;
        }
        for &neuron in &inhibitory {
            net.add_external_current(neuron, 2.0)?;
        }

        // A little background Poisson drive prevents a completely silent
        // network without scripting any behaviour.
        for _ in 0..3 {
            let target = local[rng.range_usize(0, local.len() - 1)];
            if rng.chance(30.0 * config.dt_ms / 1000.0) {
                net.add_external_current(target, 35.0)?;
            }
        }

        let report = net.step();
        total_spikes += report.spikes as u64;

        let bin = ((report.time_ms / bin_ms) as usize).min(bins - 1);
        for &spike in net.last_spikes() {
            let group_id = neuron_group[spike as usize];
            if stimulated {
                stimulus_spikes[group_id] += 1;
            } else {
                baseline_spikes[group_id] += 1;
            }
            spike_bins[spike as usize * bins + bin] += 1;
        }
    }
    let elapsed = wall_start.elapsed();
    let final_weights = net.weight_stats();

    println!("simulation");
    println!("----------");
    println!(
        "steps {} | spikes {} | {:.1} spikes/s | wall {:.3} s | {:.0} steps/s | {:.1}x real time",
        net.step_count(),
        total_spikes,
        total_spikes as f64 / config.duration_s,
        elapsed.as_secs_f64(),
        net.step_count() as f64 / elapsed.as_secs_f64(),
        config.duration_s / elapsed.as_secs_f64()
    );
    println!(
        "heap estimate {:.2} MiB | simulated {:.3} s | STDP updates: {} potentiation, {} depression, {} clamped",
        net.memory_bytes_estimate() as f64 / (1024.0 * 1024.0),
        net.simulated_seconds(),
        net.learning_stats().potentiation_updates,
        net.learning_stats().depression_updates,
        net.learning_stats().clamped_updates
    );
    println!(
        "final weights: min {:.2} | mean {:.2} | max {:.2} mV (total {:.1})\n",
        final_weights.min, final_weights.mean, final_weights.max, final_weights.total
    );

    print_group_stats(&net, config.duration_s);
    println!();
    print_stimulus_response(&net, &stimulus_spikes, &baseline_spikes, config.duration_s);
    println!();
    print_activity_sparkline(&spike_bins, net.neurons(), bins, config.duration_s);
    println!();
    print_raster(&net, &spike_bins, bins, config.duration_s);

    println!("\nNotes");
    println!("-----");
    println!("• This is phase 1: a neural substrate, not yet a fly.");
    println!(
        "• Sensorimotor organs, metabolism, the world, and the desktop shell are later phases."
    );
    println!("• The stimulus window is 0.5–1.5 s; compare firing rates inside vs outside it.");
    println!("• Run `cargo test` for the LIF, delay, inhibition, and STDP specifications.");
    println!("• Run `cargo run --release --bin brain-bench -- --steps 500` to benchmark scaling.");

    Ok(())
}

fn parse_args() -> Result<Option<DemoConfig>, Box<dyn Error>> {
    let mut config = DemoConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--duration" => {
                let value = args.next().ok_or("--duration needs a value in seconds")?;
                config.duration_s = value.parse()?;
                if !config.duration_s.is_finite() || config.duration_s <= 0.0 {
                    return Err("--duration must be a positive number".into());
                }
            }
            "--dt" => {
                let value = args.next().ok_or("--dt needs a value in milliseconds")?;
                config.dt_ms = value.parse()?;
            }
            "--seed" => {
                let value = args.next().ok_or("--seed needs an integer")?;
                config.seed = value.parse()?;
            }
            "--bins" => {
                let value = args.next().ok_or("--bins needs an integer")?;
                config.bins = value.parse()?;
            }
            "--no-plasticity" => config.plasticity = false,
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(
        "Desktop Fly — phase 1 neural demo\n\
         \n\
         Usage: desktop-fly [OPTIONS]\n\
         \n\
         Options:\n\
           --duration <SECONDS>  simulated duration (default 2.0)\n\
           --dt <MS>             simulation timestep (default 0.25)\n\
           --seed <INTEGER>      deterministic RNG seed (default 42)\n\
           --bins <INTEGER>      raster columns (default 100)\n\
           --no-plasticity       freeze STDP weights\n\
           -h, --help            show this help\n\
         \n\
         This phase demonstrates the spiking neural substrate only."
    );
}

fn build_network(dt_ms: f32, seed: u64, plasticity: bool) -> Result<Network, Box<dyn Error>> {
    let mut net = Network::new(dt_ms, 64)?;
    net.set_learning_enabled(plasticity);

    let excitatory = NeuronParams::default();
    let inhibitory = NeuronParams::fast_inhibitory();

    let sensory = net.add_group("sensory", 12, NeuronKind::Excitatory, excitatory)?;
    let local = net.add_group("local", 63, NeuronKind::Excitatory, excitatory)?;
    let inter = net.add_group("inhibitory", 25, NeuronKind::Inhibitory, inhibitory)?;

    let mut rng = Rng::new(seed);

    let totals = vec![
        (
            "sensory -> local",
            net.connect_random(
                sensory,
                local,
                RandomProjection {
                    probability: 0.35,
                    weight_mean: 8.0,
                    weight_jitter: 2.0,
                    delay_min_steps: 1,
                    delay_max_steps: 6,
                },
                &mut rng,
            )?,
        ),
        (
            "sensory -> inhibitory",
            net.connect_random(
                sensory,
                inter,
                RandomProjection {
                    probability: 0.25,
                    weight_mean: 8.0,
                    weight_jitter: 2.0,
                    delay_min_steps: 1,
                    delay_max_steps: 6,
                },
                &mut rng,
            )?,
        ),
        (
            "local -> local",
            net.connect_random(
                local,
                local,
                RandomProjection {
                    probability: 0.18,
                    weight_mean: 6.0,
                    weight_jitter: 1.5,
                    delay_min_steps: 1,
                    delay_max_steps: 8,
                },
                &mut rng,
            )?,
        ),
        (
            "local -> sensory (feedback)",
            net.connect_random(
                local,
                sensory,
                RandomProjection {
                    probability: 0.05,
                    weight_mean: 4.0,
                    weight_jitter: 1.0,
                    delay_min_steps: 1,
                    delay_max_steps: 8,
                },
                &mut rng,
            )?,
        ),
        (
            "local -> inhibitory",
            net.connect_random(
                local,
                inter,
                RandomProjection {
                    probability: 0.30,
                    weight_mean: 8.0,
                    weight_jitter: 2.0,
                    delay_min_steps: 1,
                    delay_max_steps: 6,
                },
                &mut rng,
            )?,
        ),
        (
            "inhibitory -> local",
            net.connect_random(
                inter,
                local,
                RandomProjection {
                    probability: 0.32,
                    weight_mean: 28.0,
                    weight_jitter: 6.0,
                    delay_min_steps: 1,
                    delay_max_steps: 4,
                },
                &mut rng,
            )?,
        ),
        (
            "inhibitory -> inhibitory",
            net.connect_random(
                inter,
                inter,
                RandomProjection {
                    probability: 0.08,
                    weight_mean: 16.0,
                    weight_jitter: 4.0,
                    delay_min_steps: 1,
                    delay_max_steps: 4,
                },
                &mut rng,
            )?,
        ),
    ];

    println!("projections");
    for (name, count) in totals {
        println!("  {name:<28} {count:>5} synapses");
    }
    println!("  {:<28} {:>5} synapses", "total", net.synapse_count());
    net.finalize();
    Ok(net)
}

fn print_group_stats(net: &Network, duration_s: f64) {
    println!("group activity (global indices)");
    println!("------------------------------");
    println!(
        "{:<12} {:>4} {:>9} {:>10} {:>8} {:>10}",
        "group", "N", "spikes", "mean Hz", "active", "mean V"
    );
    for group in net.groups() {
        let mut spikes = 0u64;
        let mut active = 0usize;
        let mut voltage_sum = 0.0f64;
        for neuron in group.range() {
            let count = net.neuron_spike_count(neuron).unwrap_or(0);
            spikes += u64::from(count);
            if count > 0 {
                active += 1;
            }
            voltage_sum += f64::from(net.neuron_voltage(neuron).unwrap_or(0.0));
        }
        let rate = spikes as f64 / (group.len() as f64 * duration_s);
        let mean_v = voltage_sum / group.len() as f64;
        println!(
            "{:<12} {:>4} {:>9} {:>10.1} {:>8} {:>10.1}",
            group.name,
            group.len(),
            spikes,
            rate,
            format!("{active}/{}", group.len()),
            mean_v
        );
    }
}

fn print_stimulus_response(
    net: &Network,
    stimulus_spikes: &[u64],
    baseline_spikes: &[u64],
    duration_s: f64,
) {
    let duration_ms = duration_s * 1000.0;
    let start = STIM_START_MS.min(duration_ms);
    let end = STIM_END_MS.min(duration_ms).max(start);
    let stimulus_seconds = (end - start) / 1000.0;
    let baseline_seconds = (duration_s - stimulus_seconds).max(0.0);

    println!(
        "input response (sensory drive: 40 Hz baseline → 100 Hz during {:.0}–{:.0} ms)",
        STIM_START_MS, STIM_END_MS
    );
    println!("------------------------------------------------------------------");
    println!(
        "{:<12} {:>13} {:>13} {:>9}",
        "group", "baseline Hz", "stimulus Hz", "ratio"
    );
    for (group_id, group) in net.groups().iter().enumerate() {
        let baseline_hz = if baseline_seconds > 0.0 {
            baseline_spikes[group_id] as f64 / (group.len() as f64 * baseline_seconds)
        } else {
            0.0
        };
        let stimulus_hz = if stimulus_seconds > 0.0 {
            stimulus_spikes[group_id] as f64 / (group.len() as f64 * stimulus_seconds)
        } else {
            0.0
        };
        let ratio = if baseline_hz > 0.0 {
            format!("{:.2}x", stimulus_hz / baseline_hz)
        } else {
            "—".to_string()
        };
        println!(
            "{:<12} {:>13.1} {:>13.1} {:>9}",
            group.name, baseline_hz, stimulus_hz, ratio
        );
    }
}

fn print_activity_sparkline(spike_bins: &[u32], neurons: usize, bins: usize, duration_s: f64) {
    let mut totals = vec![0u32; bins];
    for neuron in 0..neurons {
        for bin in 0..bins {
            totals[bin] += spike_bins[neuron * bins + bin];
        }
    }
    let max = totals.iter().copied().max().unwrap_or(0).max(1);
    let symbols = b" .:-=+*#%@";
    let mut line = String::with_capacity(bins);
    for &total in &totals {
        let level =
            (f64::from(total) / f64::from(max) * (symbols.len() - 1) as f64).round() as usize;
        line.push(symbols[level] as char);
    }
    println!(
        "network activity ({} bins, {:.0} ms/bin, 0 → {:.1} s)",
        bins,
        duration_s * 1000.0 / bins as f64,
        duration_s
    );
    println!("{line}");
}

fn print_raster(net: &Network, spike_bins: &[u32], bins: usize, duration_s: f64) {
    println!(
        "spike raster ({:.0} ms per column; . = 1, : = 2, + = 3, * = 4, # = 5+ spikes)",
        duration_s * 1000.0 / bins as f64
    );
    let mut axis = String::with_capacity(bins);
    for bin in 0..bins {
        axis.push(if bin % 10 == 0 { '|' } else { '-' });
    }
    println!("     +{axis}+");
    for group in net.groups() {
        println!(
            "     {} ({} neurons, {})",
            group.name,
            group.len(),
            group.kind.as_str()
        );
        for neuron in group.range() {
            let mut row = String::with_capacity(bins);
            for bin in 0..bins {
                let count = spike_bins[neuron * bins + bin];
                row.push(match count {
                    0 => ' ',
                    1 => '.',
                    2 => ':',
                    3 => '+',
                    4 => '*',
                    _ => '#',
                });
            }
            println!("{neuron:>4} |{row}|");
        }
    }
    println!("     +{axis}+");
    println!("     0 ms");
    println!(
        "     stimulus window: {:.0}–{:.0} ms | total {:.0} ms",
        STIM_START_MS,
        STIM_END_MS,
        duration_s * 1000.0
    );
}
