//! Phase 3 demo: a closed sensorimotor loop with a body.
//!
//! The fly samples a small sensory scene, injects receptor currents into its
//! spiking network, filters motor spikes into rates, and moves a 2D body. No
//! movement is scripted. This binary is headless; the desktop overlay is a
//! later phase.

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use desktop_fly::monitoring::{connectivity_summary, group_snapshots, weight_summary};
use desktop_fly::senses::SensoryScene;
use desktop_fly::{build_organism, Organism, OrganismConfig, Rng};

#[derive(Clone, Debug)]
struct DemoConfig {
    neurons: usize,
    duration_s: f64,
    dt_ms: f32,
    seed: u64,
    plasticity: bool,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            neurons: 1_000,
            duration_s: 20.0,
            dt_ms: 0.25,
            seed: 42,
            plasticity: true,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fly-organism: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let Some(config) = parse_args()? else {
        print_help();
        return Ok(());
    };

    let mut organism_config = OrganismConfig::new(config.neurons);
    organism_config.dt_ms = config.dt_ms;
    organism_config.seed = config.seed;
    organism_config.plasticity = config.plasticity;
    let mut organism = build_organism(&organism_config)?;
    let scene = organism.scene;
    let initial_weights = weight_summary(&organism.network);

    println!("Desktop Fly — phase 3 organism");
    println!("=============================");
    println!(
        "{} neurons | {:.2} s | dt {:.3} ms | seed {} | plasticity {}\n",
        organism.neurons(),
        config.duration_s,
        organism.network.dt_ms(),
        config.seed,
        if config.plasticity { "on" } else { "off" }
    );

    print_groups(&organism);
    println!();
    print_projections(&organism);
    println!();
    print_weights(&initial_weights);
    println!();
    print_scene(&scene);
    println!();

    let steps = ((config.duration_s * 1000.0) / f64::from(organism.network.dt_ms())).round() as u64;
    let mut rng = Rng::new(config.seed ^ 0xB7E1_5A2C_9D4F_0E63);
    let sample_every = (steps / 10).max(1);
    let path_stride = (steps / 4_000).max(1);
    let mut path = Vec::with_capacity((steps / path_stride) as usize + 2);
    path.push(organism.body.position());

    let mut sensor_totals = [0.0f64; 4];
    let mut motor_totals = [0.0f64; 3];
    let mut samples = 0u64;
    let mut max_speed = 0.0f32;
    let mut total_spikes = 0u64;

    println!("simulation");
    println!("----------");
    let wall_start = Instant::now();
    for step in 0..steps {
        organism.step(&mut rng)?;
        total_spikes += organism.network.last_spikes().len() as u64;
        max_speed = max_speed.max(organism.body.speed);

        if step % path_stride == 0 {
            path.push(organism.body.position());
        }
        if step % sample_every == 0 {
            let frame = organism.last_frame;
            let rates = organism.last_rates;
            let drive = organism.last_drive;
            sensor_totals[0] += f64::from(frame.vision_left);
            sensor_totals[1] += f64::from(frame.vision_right);
            sensor_totals[2] += f64::from(frame.odour);
            sensor_totals[3] += f64::from(frame.touch);
            motor_totals[0] += f64::from(rates.forward_hz);
            motor_totals[1] += f64::from(rates.left_hz);
            motor_totals[2] += f64::from(rates.right_hz);
            samples += 1;
            println!(
                "t={:>5.1}s pos=({:>7.1},{:>7.1}) hd={:>6.2} v={:>5.1} | vis {:.2}/{:.2} od {:.2} touch {:.2} | motor f {:>5.1} l {:>5.1} r {:>5.1} | drive {:>5.1}/{:>+5.1}",
                step as f64 * f64::from(organism.network.dt_ms()) / 1000.0,
                organism.body.x,
                organism.body.y,
                organism.body.heading,
                organism.body.speed,
                frame.vision_left,
                frame.vision_right,
                frame.odour,
                frame.touch,
                rates.forward_hz,
                rates.left_hz,
                rates.right_hz,
                drive.forward_hz,
                drive.turn_hz
            );
        }
    }
    path.push(organism.body.position());
    let elapsed = wall_start.elapsed();
    let final_weights = weight_summary(&organism.network);

    println!();
    print_body(
        &organism,
        max_speed,
        total_spikes,
        elapsed.as_secs_f64(),
        config.duration_s,
    );
    println!();
    print_group_stats(&organism, config.duration_s);
    println!();
    print_sensor_motor_summary(&sensor_totals, &motor_totals, samples);
    println!();
    print_connectivity(&organism);
    println!();
    print_note(&initial_weights, &final_weights);
    println!();
    print_path(&path, &scene);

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
            "--no-plasticity" => config.plasticity = false,
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(concat!(
        "Desktop Fly — phase 3 organism demo\n",
        "\n",
        "Usage: fly-organism [OPTIONS]\n",
        "\n",
        "Options:\n",
        "  --neurons <N>        1000 (default), supports 100 and 10000\n",
        "  --duration <SECONDS> simulated duration (default 20.0)\n",
        "  --dt <MS>            simulation timestep (default 0.25)\n",
        "  --seed <INTEGER>     deterministic RNG seed (default 42)\n",
        "  --no-plasticity      freeze STDP weights\n",
        "  -h, --help           show this help\n",
        "\n",
        "Sensors are synthetic receptor currents. Movement comes only from\n",
        "filtered motor-neuron activity; no path is scripted."
    ));
}

fn print_groups(organism: &Organism) {
    println!("groups");
    for group in organism.network.groups() {
        println!(
            "  {:<16} {:>6} neurons  {}",
            group.name,
            group.len(),
            group.kind.as_str()
        );
    }
}

fn print_projections(organism: &Organism) {
    println!("projections");
    for projection in &organism.projections {
        println!(
            "  {:<32} {:>7} synapses",
            projection.name, projection.synapses
        );
    }
    println!(
        "  {:<32} {:>7} synapses ({:.2} avg outgoing per neuron)",
        "total",
        organism.synapses(),
        organism.synapses() as f64 / organism.neurons() as f64
    );
}

fn print_weights(summary: &desktop_fly::monitoring::WeightSummary) {
    println!(
        "initial weights: E {} mean {:.2} mV | I {} mean {:.2} mV | all {:.2}..{:.2} mean {:.2}",
        summary.excitatory_count,
        summary.excitatory_mean,
        summary.inhibitory_count,
        summary.inhibitory_mean,
        summary.min,
        summary.max,
        summary.mean
    );
}

fn print_scene(scene: &SensoryScene) {
    println!("sensory scene");
    println!(
        "  light ({:.0},{:.0}) intensity {:.2} | odour ({:.0},{:.0}) intensity {:.2} | touch surface x={:.0} range {:.0}",
        scene.light[0],
        scene.light[1],
        scene.light_intensity,
        scene.odour[0],
        scene.odour[1],
        scene.odour_intensity,
        scene.touch_x,
        scene.touch_range
    );
    println!("  (placeholder scene for receptor encoding; not the phase-6 world)");
}

fn print_body(
    organism: &Organism,
    max_speed: f32,
    total_spikes: u64,
    wall_s: f64,
    duration_s: f64,
) {
    let body = &organism.body;
    let steps = organism.network.step_count();
    println!("body");
    println!("----");
    println!(
        "final position ({:.2}, {:.2}) | heading {:.3} rad | speed {:.2} | max speed {:.2}",
        body.x, body.y, body.heading, body.speed, max_speed
    );
    println!(
        "path length {:.2} | net displacement {:.2} | {:.0} steps | {:.1} spikes/s",
        body.distance_travelled,
        body.x.hypot(body.y),
        steps,
        total_spikes as f64 / duration_s
    );
    println!(
        "wall {:.3} s | {:.0} steps/s | {:.1}x real time | heap estimate {:.2} MiB",
        wall_s,
        steps as f64 / wall_s,
        duration_s / wall_s,
        organism.network.memory_bytes_estimate() as f64 / (1024.0 * 1024.0)
    );
}

fn print_group_stats(organism: &Organism, duration_s: f64) {
    let snapshots = group_snapshots(&organism.network, duration_s);
    println!("group activity");
    println!("--------------");
    println!(
        "{:<16} {:>6} {:>9} {:>10} {:>8} {:>10}",
        "group", "N", "spikes", "mean Hz", "active", "mean V"
    );
    for snapshot in snapshots {
        println!(
            "{:<16} {:>6} {:>9} {:>10.2} {:>8} {:>10.1}",
            snapshot.name,
            snapshot.neurons,
            snapshot.spikes,
            snapshot.rate_hz,
            format!("{}/{}", snapshot.active_neurons, snapshot.neurons),
            snapshot.mean_voltage_mv
        );
    }
}

fn print_sensor_motor_summary(sensor_totals: &[f64; 4], motor_totals: &[f64; 3], samples: u64) {
    let samples = samples.max(1) as f64;
    println!("sensor and motor means (sampled)");
    println!("--------------------------------");
    println!(
        "vision left {:.3} | right {:.3} | odour {:.3} | touch {:.3}",
        sensor_totals[0] / samples,
        sensor_totals[1] / samples,
        sensor_totals[2] / samples,
        sensor_totals[3] / samples
    );
    println!(
        "motor forward {:.2} Hz | left {:.2} Hz | right {:.2} Hz | turn balance {:+.2} Hz",
        motor_totals[0] / samples,
        motor_totals[1] / samples,
        motor_totals[2] / samples,
        (motor_totals[2] - motor_totals[1]) / samples
    );
}

fn print_connectivity(organism: &Organism) {
    let summary = connectivity_summary(&organism.network);
    println!(
        "connectivity (synapses; E {} / I {}, total {})",
        summary.excitatory,
        summary.inhibitory,
        summary.total()
    );
    print!("{:<16}", "from \\ to");
    for name in &summary.names {
        print!("{name:>8}");
    }
    println!();
    for (pre, name) in summary.names.iter().enumerate() {
        print!("{name:<16}");
        for count in &summary.matrix[pre] {
            print!("{count:>8}");
        }
        println!();
    }
}

fn print_note(
    initial_weights: &desktop_fly::monitoring::WeightSummary,
    final_weights: &desktop_fly::monitoring::WeightSummary,
) {
    println!(
        "final weights: mean {:.2} mV ({:+.1}% from initial)",
        final_weights.mean,
        if initial_weights.mean > 0.0 {
            (final_weights.mean / initial_weights.mean - 1.0) * 100.0
        } else {
            0.0
        }
    );
    println!("Notes");
    println!("-----");
    println!("• Movement is integrated from filtered motor-neuron spikes only.");
    println!("• Sensors are synthetic receptor currents, not real vision or olfaction.");
    println!(
        "• The scene is a placeholder; food, obstacles, learning, and survival are later phases."
    );
    println!("• Ground walking and turning are implemented; flying, feeding, and rest are TODO.");
}

fn print_path(points: &[[f64; 2]], scene: &SensoryScene) {
    if points.is_empty() {
        return;
    }
    let width = 72usize;
    let height = 22usize;
    let mut min_x = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let mut max_x = points
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut min_y = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let mut max_y = points
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    for point in [scene.light, scene.odour] {
        min_x = min_x.min(point[0]);
        max_x = max_x.max(point[0]);
        min_y = min_y.min(point[1]);
        max_y = max_y.max(point[1]);
    }
    min_x = min_x.min(scene.touch_x);
    max_x = max_x.max(scene.touch_x);
    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let pad_x = span_x * 0.08;
    let pad_y = span_y * 0.08;
    min_x -= pad_x;
    max_x += pad_x;
    min_y -= pad_y;
    max_y += pad_y;

    let mut grid = vec![vec![' '; width]; height];
    let mut put = |point: [f64; 2], symbol: char| {
        let x = ((point[0] - min_x) / (max_x - min_x) * (width - 1) as f64)
            .round()
            .clamp(0.0, (width - 1) as f64) as usize;
        let y = ((max_y - point[1]) / (max_y - min_y) * (height - 1) as f64)
            .round()
            .clamp(0.0, (height - 1) as f64) as usize;
        grid[y][x] = symbol;
    };

    for point in points {
        put(*point, '*');
    }
    put(points[0], 'S');
    put(*points.last().unwrap(), 'E');
    put(scene.light, 'L');
    put(scene.odour, 'O');
    drop(put);
    for (row, cells) in grid.iter().enumerate() {
        let y = max_y - (row as f64 / (height - 1) as f64) * (max_y - min_y);
        let line: String = cells.iter().collect();
        println!("{y:>8.1} |{line}|");
    }
    println!("         +{}+", "-".repeat(width));
    println!(
        "          x {:.0}..{:.0} | S start, E end, L light, O odour, * path",
        min_x, max_x
    );
}
