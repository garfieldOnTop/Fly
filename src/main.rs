//! Phase 2 demo: build an inspectable cortical circuit at 100, 1,000 or
//! 10,000 neurons, stimulate its sensory group, and report network activity.
//!
//! This binary is still only the neural substrate. There is no fly body,
//! world, or desktop overlay. The point of this phase is to show that the same
//! circuit scales, remains stable, and can be inspected at group level.

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use desktop_fly::circuit::{build_circuit, Circuit, CircuitConfig, STIM_END_MS, STIM_START_MS};
use desktop_fly::monitoring::{
    connectivity_summary, group_snapshots, weight_summary, ActivityTrace, WeightSummary,
};
use desktop_fly::{Network, Rng};

#[derive(Clone, Debug)]
struct DemoConfig {
    neurons: usize,
    duration_s: f64,
    dt_ms: f32,
    seed: u64,
    plasticity: bool,
    bins: usize,
    raster: bool,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            neurons: 100,
            duration_s: 2.0,
            dt_ms: 0.25,
            seed: 42,
            plasticity: true,
            bins: 100,
            raster: true,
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

    println!("Desktop Fly — phase 2 cortical circuit");
    println!("=====================================");
    println!(
        "{} LIF neurons | sparse delayed synapses | pair-based STDP\n\
         duration {:.2} s | dt {:.3} ms | seed {} | plasticity {}\n",
        config.neurons,
        config.duration_s,
        config.dt_ms,
        config.seed,
        if config.plasticity { "on" } else { "off" }
    );

    let mut circuit = build_circuit(&CircuitConfig {
        neurons: config.neurons,
        dt_ms: config.dt_ms,
        seed: config.seed,
        plasticity: config.plasticity,
    })?;
    let initial_weights = weight_summary(&circuit.network);

    println!("groups");
    for group in circuit.network.groups() {
        println!(
            "  {:<12} {:>6} neurons  {}",
            group.name,
            group.len(),
            group.kind.as_str()
        );
    }
    println!();
    println!("projections");
    for projection in &circuit.projections {
        println!(
            "  {:<28} {:>7} synapses",
            projection.name, projection.synapses
        );
    }
    println!(
        "  {:<28} {:>7} synapses ({:.2} avg outgoing per neuron)",
        "total",
        circuit.synapses(),
        circuit.synapses() as f64 / circuit.neurons() as f64
    );
    print_weights("initial weights", &initial_weights);
    println!();

    let mut rng = Rng::new(config.seed ^ 0xD1B5_4A32_D192_ED03);
    let steps = ((config.duration_s * 1000.0) / f64::from(config.dt_ms)).round() as u64;
    let bins = config.bins.max(1);
    let bin_ms = config.duration_s * 1000.0 / bins as f64;
    let mut spike_bins = vec![0u32; circuit.neurons() * bins];
    let mut trace = ActivityTrace::new(&circuit.network, bin_ms, bins);
    let mut total_spikes = 0u64;

    let neuron_group = neuron_group_map(&circuit.network);
    let mut stimulus_spikes = vec![0u64; circuit.network.groups().len()];
    let mut baseline_spikes = vec![0u64; circuit.network.groups().len()];

    let wall_start = Instant::now();
    for _ in 0..steps {
        let stimulated = Circuit::stimulus_active(circuit.network.time_ms());
        circuit.drive(&mut rng, stimulated)?;
        let report = circuit.network.step();
        total_spikes += report.spikes as u64;

        trace.record(&circuit.network, report.time_ms);
        let bin = ((report.time_ms / bin_ms) as usize).min(bins - 1);
        for &spike in circuit.network.last_spikes() {
            let group = neuron_group[spike as usize];
            if stimulated {
                stimulus_spikes[group] += 1;
            } else {
                baseline_spikes[group] += 1;
            }
            spike_bins[spike as usize * bins + bin] += 1;
        }
    }
    let elapsed = wall_start.elapsed();
    let final_weights = weight_summary(&circuit.network);

    println!("simulation");
    println!("----------");
    println!(
        "steps {} | spikes {} | {:.1} spikes/s | wall {:.3} s | {:.0} steps/s | {:.1}x real time",
        circuit.network.step_count(),
        total_spikes,
        total_spikes as f64 / config.duration_s,
        elapsed.as_secs_f64(),
        circuit.network.step_count() as f64 / elapsed.as_secs_f64(),
        config.duration_s / elapsed.as_secs_f64()
    );
    println!(
        "heap estimate {:.2} MiB | simulated {:.3} s | STDP updates: {} potentiation, {} depression, {} clamped",
        circuit.network.memory_bytes_estimate() as f64 / (1024.0 * 1024.0),
        circuit.network.simulated_seconds(),
        circuit.network.learning_stats().potentiation_updates,
        circuit.network.learning_stats().depression_updates,
        circuit.network.learning_stats().clamped_updates
    );
    print_weights("final weights", &final_weights);
    println!();

    let snapshots = group_snapshots(&circuit.network, config.duration_s);
    print_group_stats(&snapshots);
    println!();
    print_connectivity(&circuit);
    println!();
    print_stimulus_response(
        &snapshots,
        &stimulus_spikes,
        &baseline_spikes,
        config.duration_s,
    );
    println!();
    print_activity(&trace, config.duration_s);
    if config.raster {
        println!();
        print_raster(&circuit, &spike_bins, bins, config.duration_s);
    }

    println!("\nNotes");
    println!("-----");
    println!("• This is the phase 2 neural circuit demo, not the whole fly.");
    println!("• See fly-organism for the body, senses, and survival loop.");
    println!("• The full world, learning, and desktop shell are later phases.");
    println!("• All activity is produced by the network; the stimulus only injects current.");
    println!("• Group sizes and in-degree stay comparable as the circuit scales.");
    println!("• Use `brain-stability` for the multi-seed stability sweep.");

    Ok(())
}

fn parse_args() -> Result<Option<DemoConfig>, Box<dyn Error>> {
    let mut config = DemoConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--neurons" => {
                config.neurons = args.next().ok_or("--neurons needs a value")?.parse()?;
            }
            "--duration" => {
                let value = args.next().ok_or("--duration needs a value in seconds")?;
                config.duration_s = value.parse()?;
                if !config.duration_s.is_finite() || config.duration_s <= 0.0 {
                    return Err("--duration must be a positive number".into());
                }
            }
            "--dt" => {
                config.dt_ms = args
                    .next()
                    .ok_or("--dt needs a value in milliseconds")?
                    .parse()?;
            }
            "--seed" => {
                config.seed = args.next().ok_or("--seed needs an integer")?.parse()?;
            }
            "--bins" => {
                config.bins = args.next().ok_or("--bins needs an integer")?.parse()?;
            }
            "--no-plasticity" => config.plasticity = false,
            "--no-raster" => config.raster = false,
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(concat!(
        "Desktop Fly — phase 2 cortical circuit demo\n",
        "\n",
        "Usage: desktop-fly [OPTIONS]\n",
        "\n",
        "Options:\n",
        "  --neurons <N>        100 (default), 1000, or 10000\n",
        "  --duration <SECONDS> simulated duration (default 2.0)\n",
        "  --dt <MS>            simulation timestep (default 0.25)\n",
        "  --seed <INTEGER>     deterministic RNG seed (default 42)\n",
        "  --bins <INTEGER>     raster columns (default 100)\n",
        "  --no-plasticity      freeze STDP weights\n",
        "  --no-raster          skip the spike raster\n",
        "  -h, --help           show this help"
    ));
}

fn neuron_group_map(net: &Network) -> Vec<usize> {
    let mut map = vec![0usize; net.neurons()];
    for (id, group) in net.groups().iter().enumerate() {
        for neuron in group.range() {
            map[neuron] = id;
        }
    }
    map
}

fn print_weights(label: &str, summary: &WeightSummary) {
    println!(
        "{label}: E {} synapses mean {:.2} mV | I {} synapses mean {:.2} mV | all {:.2}..{:.2} mean {:.2}",
        summary.excitatory_count,
        summary.excitatory_mean,
        summary.inhibitory_count,
        summary.inhibitory_mean,
        summary.min,
        summary.max,
        summary.mean
    );
}

fn print_group_stats(snapshots: &[desktop_fly::monitoring::GroupSnapshot]) {
    println!("group activity");
    println!("--------------");
    println!(
        "{:<12} {:>6} {:>9} {:>10} {:>8} {:>10} {:>12}",
        "group", "N", "spikes", "mean Hz", "active", "mean V", "out weight"
    );
    for snapshot in snapshots {
        println!(
            "{:<12} {:>6} {:>9} {:>10.2} {:>8} {:>10.1} {:>12.2}",
            snapshot.name,
            snapshot.neurons,
            snapshot.spikes,
            snapshot.rate_hz,
            format!("{}/{}", snapshot.active_neurons, snapshot.neurons),
            snapshot.mean_voltage_mv,
            snapshot.mean_outgoing_weight
        );
    }
}

fn print_connectivity(circuit: &Circuit) {
    let summary = connectivity_summary(&circuit.network);
    println!(
        "connectivity (synapses; E {} / I {}, total {})",
        summary.excitatory,
        summary.inhibitory,
        summary.total()
    );
    print!("{:<14}", "from \\ to");
    for name in &summary.names {
        print!("{name:>14}");
    }
    println!();
    for (pre, name) in summary.names.iter().enumerate() {
        print!("{name:<14}");
        for count in &summary.matrix[pre] {
            print!("{count:>14}");
        }
        println!();
    }
}

fn print_stimulus_response(
    snapshots: &[desktop_fly::monitoring::GroupSnapshot],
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
    for (group_id, snapshot) in snapshots.iter().enumerate() {
        let baseline_hz = if baseline_seconds > 0.0 {
            baseline_spikes[group_id] as f64 / (snapshot.neurons as f64 * baseline_seconds)
        } else {
            0.0
        };
        let stimulus_hz = if stimulus_seconds > 0.0 {
            stimulus_spikes[group_id] as f64 / (snapshot.neurons as f64 * stimulus_seconds)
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
            snapshot.name, baseline_hz, stimulus_hz, ratio
        );
    }
}

fn print_activity(trace: &ActivityTrace, duration_s: f64) {
    let bins = trace.bins();
    let bin_ms = trace.bin_ms();
    let aggregate: Vec<u64> = (0..bins).map(|bin| trace.total_bin(bin)).collect();
    println!(
        "network activity ({} bins, {:.0} ms/bin, 0 → {:.2} s)",
        bins, bin_ms, duration_s
    );
    println!("{}", sparkline(&aggregate));

    for group in 0..trace.group_names().len() {
        let counts: Vec<u64> = (0..bins).map(|bin| trace.group_bin(group, bin)).collect();
        println!("{:<12} {}", trace.group_names()[group], sparkline(&counts));
    }
}

fn sparkline(counts: &[u64]) -> String {
    let max = counts.iter().copied().max().unwrap_or(0).max(1);
    let symbols = b" .:-=+*#%@";
    let mut line = String::with_capacity(counts.len());
    for &count in counts {
        let level = (count as f64 / max as f64 * (symbols.len() - 1) as f64).round() as usize;
        line.push(symbols[level] as char);
    }
    line
}

fn print_raster(circuit: &Circuit, spike_bins: &[u32], bins: usize, duration_s: f64) {
    let net = &circuit.network;
    let total_rows = 120usize;
    let groups = net.groups().len();
    let per_group_limit = (total_rows / groups.max(1)).max(1);
    let sampled = net.neurons() > total_rows;

    println!(
        "spike raster ({:.0} ms per column; . = 1, : = 2, + = 3, * = 4, # = 5+ spikes){}",
        duration_s * 1000.0 / bins as f64,
        if sampled { " [sampled rows]" } else { "" }
    );
    let mut axis = String::with_capacity(bins);
    for bin in 0..bins {
        axis.push(if bin % 10 == 0 { '|' } else { '-' });
    }
    println!("     +{axis}+");
    for group in net.groups() {
        let stride = group.len().div_ceil(per_group_limit);
        let shown = group
            .range()
            .step_by(stride.max(1))
            .take(per_group_limit)
            .count();
        println!(
            "     {} ({} neurons, {}, showing {})",
            group.name,
            group.len(),
            group.kind.as_str(),
            shown
        );
        for neuron in group.range().step_by(stride.max(1)).take(per_group_limit) {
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
