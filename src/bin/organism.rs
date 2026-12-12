//! Closed sensorimotor demo with survival, reward learning, and memory.
//!
//! The fly samples a small sensory scene, injects receptor currents into its
//! spiking network, filters motor spikes into rates, and moves a 2D body. Hunger,
//! energy, feeding, and rest modulate receptor gain and background drive; food
//! and rest raise a reward trace that scales excitatory STDP; feeding encodes the
//! food location into a spatial memory that biases visual input. No movement is
//! scripted. This binary is headless; the desktop overlay is a later phase.

use std::error::Error;
use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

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
    live: Option<bool>,
    refresh_ms: u64,
    speed: Option<f64>,
    food_amount: f32,
    food_at_light: bool,
    reward: bool,
    memory: bool,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            neurons: 1_000,
            duration_s: 20.0,
            dt_ms: 0.25,
            seed: 42,
            plasticity: true,
            live: None,
            refresh_ms: 50,
            speed: None,
            food_amount: 12.0,
            food_at_light: false,
            reward: true,
            memory: true,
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
    organism_config.food.amount = config.food_amount;
    organism_config.reward.enabled = config.reward;
    organism_config.memory.enabled = config.memory;
    if config.food_at_light {
        organism_config.food.position = organism_config.scene.light;
    }
    let mut organism = build_organism(&organism_config)?;
    let scene = organism.scene;
    let initial_weights = weight_summary(&organism.network);

    let live = config.live.unwrap_or_else(auto_live);
    let speed = config.speed.unwrap_or(if live { 1.0 } else { 0.0 });
    if live {
        eprintln!(
            "live view at {speed}x real time; Ctrl+C stops, --no-live for plain output, --speed 0 for maximum speed"
        );
    }
    let mut live_view = LiveView::new(live, config.refresh_ms);

    if !live {
        print_intro(&organism, &config, &scene, &initial_weights);
    }

    let steps = ((config.duration_s * 1000.0) / f64::from(organism.network.dt_ms())).round() as u64;
    let dt_s = f64::from(organism.network.dt_ms()) / 1000.0;
    let throttle_every = ((0.1 / dt_s).round() as u64).max(1);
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

    if live {
        live_view.draw(&organism, 0, steps, &path, &scene);
    } else {
        println!("simulation");
        println!("----------");
    }

    let wall_start = Instant::now();
    let mut engine_time = Duration::ZERO;
    for step in 0..steps {
        let step_start = Instant::now();
        organism.step(&mut rng)?;
        engine_time += step_start.elapsed();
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
            if !live {
                println!(
                    "t={:>5.1}s pos=({:>7.1},{:>7.1}) hd={:>6.2} v={:>5.1} | vis {:.2}/{:.2} od {:.2} touch {:.2} | motor f {:>5.1} l {:>5.1} r {:>5.1} | drive {:>5.1}/{:>+5.1} | need h {:.2} e {:.2}",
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
                    drive.turn_hz,
                    organism.survival.hunger,
                    organism.survival.energy
                );
            }
        }

        if live {
            if live_view.due() {
                live_view.draw(&organism, step + 1, steps, &path, &scene);
            }
            if speed > 0.0 && step % throttle_every == 0 {
                let target = (step as f64 + 1.0) * dt_s / speed;
                let behind = target - wall_start.elapsed().as_secs_f64();
                if behind > 0.001 {
                    thread::sleep(Duration::from_secs_f64(behind.min(0.5)));
                }
            }
        }
    }
    path.push(organism.body.position());
    let elapsed = wall_start.elapsed();
    let final_weights = weight_summary(&organism.network);

    if live {
        live_view.draw(&organism, steps, steps, &path, &scene);
        live_view.finish();
        clear_screen();
        print_intro(&organism, &config, &scene, &initial_weights);
    } else {
        println!();
    }

    print_body(
        &organism,
        max_speed,
        total_spikes,
        elapsed.as_secs_f64(),
        engine_time.as_secs_f64(),
        config.duration_s,
    );
    println!();
    print_survival(&organism);
    println!();
    print_learning(&organism);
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

fn print_intro(
    organism: &Organism,
    config: &DemoConfig,
    scene: &SensoryScene,
    initial_weights: &desktop_fly::monitoring::WeightSummary,
) {
    println!("Desktop Fly — phase 5 organism");
    println!("=============================");
    println!(
        "{} neurons | {:.2} s | dt {:.3} ms | seed {} | plasticity {}\n",
        organism.neurons(),
        config.duration_s,
        organism.network.dt_ms(),
        config.seed,
        if config.plasticity { "on" } else { "off" }
    );

    print_groups(organism);
    println!();
    print_projections(organism);
    println!();
    print_weights(initial_weights);
    println!();
    print_scene(scene);
    println!();
    print_survival_setup(organism);
    println!();
    print_learning_setup(organism);
    println!();
}

fn print_survival_setup(organism: &Organism) {
    let config = &organism.config.survival;
    let initial = desktop_fly::SurvivalState::new(*config);
    let modulation = initial.modulation();
    let food = organism.config.food;
    println!("survival");
    println!(
        "  hunger {:.2} | energy {:.2} | gut 0.00 | awake",
        initial.hunger, initial.energy
    );
    println!(
        "  food {:.1} units at ({:.0},{:.0}) | radius {:.0} | bite {:.1}/s{}",
        food.amount,
        food.position[0],
        food.position[1],
        food.radius,
        food.bite_rate,
        if food.is_available() { "" } else { " (none)" }
    );
    println!(
        "  modulation vision x{:.2} | odour x{:.2} | background x{:.2}",
        modulation.vision_gain, modulation.odour_gain, modulation.background_gain
    );
    println!(
        "  hunger +{:.3}/s (+{:.3} active) | energy {:.3}/s (+{:.3} active) | rest at {:.2}",
        config.hunger_rate_per_s,
        config.activity_hunger_rate_per_s,
        config.energy_drain_per_s,
        config.activity_energy_drain_per_s,
        config.rest_enter_energy
    );
}

fn print_survival(organism: &Organism) {
    let survival = &organism.survival;
    let config = survival.config();
    let modulation = survival.modulation();
    println!("survival");
    println!("--------");
    println!(
        "hunger {:.2} (from {:.2}) | energy {:.2} (from {:.2}) | gut {:.2} | {}",
        survival.hunger,
        config.initial_hunger,
        survival.energy,
        config.initial_energy,
        survival.gut,
        if survival.resting { "resting" } else { "awake" }
    );
    println!(
        "food eaten {:.2} units | food left {:.2} | rest {:.1} s",
        survival.food_eaten, organism.food.amount, survival.rest_time_s
    );
    println!(
        "modulation vision x{:.2} | odour x{:.2} | background x{:.2}",
        modulation.vision_gain, modulation.odour_gain, modulation.background_gain
    );
}

fn print_learning_setup(organism: &Organism) {
    let reward = &organism.config.reward;
    let memory = &organism.config.memory;
    println!("learning and memory");
    println!(
        "  reward {} | trace tau {:.0} ms | LTP x{:.1} | LTD x{:.1} | food {:.2}/unit | rest {:.2}/s",
        if reward.enabled { "on" } else { "off" },
        reward.tau_ms,
        reward.ltp_gain,
        reward.ltd_gain,
        reward.food_reward_per_unit,
        reward.rest_reward_per_s
    );
    println!(
        "  spatial memory {} | recall {:.1} mV at full strength | awake decay {:.3}/s | sleep consolidation {:.3}/s",
        if memory.enabled { "on" } else { "off" },
        memory.recall_gain_mv,
        memory.awake_decay_per_s,
        memory.sleep_consolidation_per_s
    );
}

fn print_learning(organism: &Organism) {
    let stats = organism.network.learning_stats();
    let recall = organism.last_memory_recall;
    let position = organism.memory.position();
    println!("learning and memory");
    println!("--------------------");
    println!(
        "reward trace {:.3} | last reward {:.4} | rewarded updates {} | LTP {} | LTD {} | clamped {}",
        organism.network.reward_trace(),
        organism.last_reward,
        stats.rewarded_updates,
        stats.potentiation_updates,
        stats.depression_updates,
        stats.clamped_updates
    );
    match position {
        Some(position) => println!(
            "food memory ({:.1},{:.1}) | strength {:.2} | recall L {:.2} R {:.2} mV",
            position[0],
            position[1],
            organism.memory.strength(),
            recall.left_mv,
            recall.right_mv
        ),
        None => println!("food memory none | strength 0.00 | recall L 0.00 R 0.00 mV"),
    }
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
            "--live" => config.live = Some(true),
            "--no-live" => config.live = Some(false),
            "--refresh-ms" => {
                config.refresh_ms = args
                    .next()
                    .ok_or("--refresh-ms needs a value in milliseconds")?
                    .parse()?;
                if config.refresh_ms == 0 {
                    return Err("--refresh-ms must be at least 1".into());
                }
            }
            "--speed" => {
                let value: f64 = args.next().ok_or("--speed needs a number")?.parse()?;
                if !value.is_finite() || value < 0.0 {
                    return Err("--speed must be a finite non-negative number".into());
                }
                config.speed = Some(value);
            }
            "--food" => {
                let value: f32 = args.next().ok_or("--food needs an amount")?.parse()?;
                if !value.is_finite() || value < 0.0 {
                    return Err("--food must be a finite non-negative amount".into());
                }
                config.food_amount = value;
            }
            "--no-food" => config.food_amount = 0.0,
            "--food-at-light" => config.food_at_light = true,
            "--no-reward" => config.reward = false,
            "--no-memory" => config.memory = false,
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(concat!(
        "Desktop Fly — phase 5 organism demo\n",
        "\n",
        "Usage: fly-organism [OPTIONS]\n",
        "\n",
        "Options:\n",
        "  --neurons <N>        1000 (default), supports 100 and 10000\n",
        "  --duration <SECONDS> simulated duration (default 20.0)\n",
        "  --dt <MS>            simulation timestep (default 0.25)\n",
        "  --seed <INTEGER>     deterministic RNG seed (default 42)\n",
        "  --no-plasticity      freeze STDP weights\n",
        "  --no-reward          disable reward modulation of STDP\n",
        "  --no-memory          disable spatial food memory\n",
        "  --live               force the live terminal dashboard\n",
        "  --no-live            plain scrolling output (default when piped)\n",
        "  --speed <X>          live speed in simulated seconds per wall second;\n",
        "                       0 = as fast as possible (default: 1.0 with live)\n",
        "  --refresh-ms <MS>    live refresh period in wall milliseconds (default 50)\n",
        "  --food <UNITS>       food in the patch (default 12.0; 0 = none)\n",
        "  --no-food            remove the food patch\n",
        "  --food-at-light      put the food patch at the light source\n",
        "  -h, --help           show this help\n",
        "\n",
        "The live dashboard needs ANSI cursor control (Windows Terminal, VS Code,\n",
        "Git Bash). It is enabled automatically only when stdout is a terminal and\n",
        "the terminal looks ANSI-capable. Use --no-live in a plain console.\n",
        "\n",
        "Sensors are synthetic receptor currents. Movement comes only from\n",
        "filtered motor-neuron activity; no path is scripted. Hunger and energy\n",
        "change receptor gain and background drive; food and rest raise a reward\n",
        "trace that scales excitatory STDP; food location is stored in a memory\n",
        "that biases visual input. None of these set motor rates directly."
    ));
}

fn auto_live() -> bool {
    if !std::io::stdout().is_terminal() {
        return false;
    }
    if std::env::var("TERM")
        .map(|term| term == "dumb")
        .unwrap_or(false)
    {
        return false;
    }
    if cfg!(windows) {
        let set = |key: &str| std::env::var_os(key).is_some();
        set("WT_SESSION")
            || set("ANSICON")
            || set("TERM")
            || set("TERM_PROGRAM")
            || std::env::var("ConEmuANSI")
                .map(|value| value == "ON")
                .unwrap_or(false)
    } else {
        true
    }
}

fn clear_screen() {
    print!("\x1b[2J\x1b[H");
    let _ = std::io::stdout().flush();
}

/// Live terminal dashboard. ANSI cursor control only; no external crates.
struct LiveView {
    enabled: bool,
    refresh: Duration,
    last_draw: Instant,
}

impl LiveView {
    fn new(enabled: bool, refresh_ms: u64) -> Self {
        if enabled {
            print!("\x1b[?25l");
            let _ = std::io::stdout().flush();
        }
        Self {
            enabled,
            refresh: Duration::from_millis(refresh_ms.max(1)),
            last_draw: Instant::now(),
        }
    }

    fn due(&self) -> bool {
        self.enabled && self.last_draw.elapsed() >= self.refresh
    }

    fn draw(
        &mut self,
        organism: &Organism,
        step: u64,
        total: u64,
        path: &[[f64; 2]],
        scene: &SensoryScene,
    ) {
        if !self.enabled {
            return;
        }

        let dt_s = f64::from(organism.network.dt_ms()) / 1000.0;
        let time_s = step as f64 * dt_s;
        let total_s = total as f64 * dt_s;
        let body = &organism.body;
        let frame = organism.last_frame;
        let rates = organism.last_rates;
        let drive = organism.last_drive;
        let spike_rate = if time_s > 0.0 {
            organism.network.total_spikes() as f64 / time_s
        } else {
            0.0
        };

        let mut out = String::from("\x1b[H");
        push_live_line(
            &mut out,
            &format!(
                "Desktop Fly live | {} neurons | seed {} | plasticity {}",
                organism.neurons(),
                organism.config.seed,
                if organism.config.plasticity {
                    "on"
                } else {
                    "off"
                }
            ),
        );
        push_live_line(
            &mut out,
            &format!(
                "t {:>6.2} / {:<6.2} s | pos ({:>8.1},{:>8.1}) | hd {:>+6.2} | speed {:>5.1}",
                time_s, total_s, body.x, body.y, body.heading, body.speed
            ),
        );
        push_live_line(
            &mut out,
            &format!(
                "vision L {:.2} R {:.2} | odour {:.2} | touch {:.2}",
                frame.vision_left, frame.vision_right, frame.odour, frame.touch
            ),
        );
        push_live_line(
            &mut out,
            &format!(
                "motors fwd {:>5.1} | left {:>5.1} | right {:>5.1} Hz | drive {:>5.1}/{:>+5.1}",
                rates.forward_hz, rates.left_hz, rates.right_hz, drive.forward_hz, drive.turn_hz
            ),
        );
        push_live_line(
            &mut out,
            &format!(
                "hunger {:.2} | energy {:.2} | gut {:.2} | {} | food {:.1}",
                organism.survival.hunger,
                organism.survival.energy,
                organism.survival.gut,
                if organism.survival.resting {
                    "resting"
                } else {
                    "awake"
                },
                organism.food.amount
            ),
        );
        push_live_line(
            &mut out,
            &format!(
                "reward {:.2} | updates {} | memory {:.2} at {} | recall L {:.1} R {:.1}",
                organism.network.reward_trace(),
                organism.network.learning_stats().rewarded_updates,
                organism.memory.strength(),
                match organism.memory.position() {
                    Some(position) => format!("({:.0},{:.0})", position[0], position[1]),
                    None => "none".to_string(),
                },
                organism.last_memory_recall.left_mv,
                organism.last_memory_recall.right_mv
            ),
        );
        push_live_line(
            &mut out,
            &format!(
                "path {:.1} | net {:.1} | {:.0} spikes/s | gain v{:.2} o{:.2} b{:.2}",
                body.distance_travelled,
                body.x.hypot(body.y),
                spike_rate,
                organism.last_modulation.vision_gain,
                organism.last_modulation.odour_gain,
                organism.last_modulation.background_gain
            ),
        );

        if let Some(view) = render_path(path, scene, 58, 9, false) {
            push_live_line(
                &mut out,
                &format!(
                    "path x {:.0}..{:.0}  (S start, E now; L/O when in view)",
                    view.min_x, view.max_x
                ),
            );
            for row in &view.rows {
                push_live_line(&mut out, &format!("   |{row}|"));
            }
        } else {
            push_live_line(&mut out, "path (no points yet)");
        }

        print!("{out}");
        let _ = std::io::stdout().flush();
        self.last_draw = Instant::now();
    }

    fn finish(&mut self) {
        if self.enabled {
            print!("\x1b[?25h");
            let _ = std::io::stdout().flush();
            self.enabled = false;
        }
    }
}

impl Drop for LiveView {
    fn drop(&mut self) {
        if self.enabled {
            print!("\x1b[?25h");
            let _ = std::io::stdout().flush();
        }
    }
}

fn push_live_line(out: &mut String, line: &str) {
    out.push_str(line);
    out.push_str("\x1b[K\n");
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
    engine_s: f64,
    duration_s: f64,
) {
    let body = &organism.body;
    let steps = organism.network.step_count();
    let engine_s = engine_s.max(1e-9);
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
        "wall {:.3} s | engine {:.3} s | {:.0} steps/s | {:.1}x real time | heap estimate {:.2} MiB",
        wall_s,
        engine_s,
        steps as f64 / engine_s,
        duration_s / engine_s,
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
        "• The scene is a placeholder; the full world, obstacles, and desktop shell are later phases."
    );
    println!(
        "• Reward scales excitatory STDP; memory biases visual input. Neither writes a motor command."
    );
    println!("• Flying, articulated biomechanics, and sleep staging are TODO.");
}

struct PathView {
    rows: Vec<String>,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

fn render_path(
    points: &[[f64; 2]],
    scene: &SensoryScene,
    width: usize,
    height: usize,
    include_scene_in_bounds: bool,
) -> Option<PathView> {
    if points.is_empty() {
        return None;
    }
    let width = width.max(2);
    let height = height.max(2);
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

    if include_scene_in_bounds {
        for point in [scene.light, scene.odour] {
            min_x = min_x.min(point[0]);
            max_x = max_x.max(point[0]);
            min_y = min_y.min(point[1]);
            max_y = max_y.max(point[1]);
        }
        min_x = min_x.min(scene.touch_x);
        max_x = max_x.max(scene.touch_x);
    }

    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let pad_x = span_x * 0.08;
    let pad_y = span_y * 0.08;
    min_x -= pad_x;
    max_x += pad_x;
    min_y -= pad_y;
    max_y += pad_y;

    let mut grid = vec![vec![' '; width]; height];
    let to_cell = |point: [f64; 2]| -> (usize, usize) {
        let x = ((point[0] - min_x) / (max_x - min_x) * (width - 1) as f64)
            .round()
            .clamp(0.0, (width - 1) as f64) as usize;
        let y = ((max_y - point[1]) / (max_y - min_y) * (height - 1) as f64)
            .round()
            .clamp(0.0, (height - 1) as f64) as usize;
        (x, y)
    };

    for point in points {
        let (x, y) = to_cell(*point);
        grid[y][x] = '*';
    }
    let (start_x, start_y) = to_cell(points[0]);
    grid[start_y][start_x] = 'S';
    let (end_x, end_y) = to_cell(*points.last().expect("checked non-empty"));
    grid[end_y][end_x] = 'E';
    for (point, symbol) in [(scene.light, 'L'), (scene.odour, 'O')] {
        if point[0] >= min_x && point[0] <= max_x && point[1] >= min_y && point[1] <= max_y {
            let (x, y) = to_cell(point);
            grid[y][x] = symbol;
        }
    }

    let rows = grid
        .into_iter()
        .map(|cells| cells.into_iter().collect())
        .collect();
    Some(PathView {
        rows,
        min_x,
        max_x,
        min_y,
        max_y,
    })
}

fn print_path(points: &[[f64; 2]], scene: &SensoryScene) {
    let Some(view) = render_path(points, scene, 72, 22, true) else {
        return;
    };
    let height = view.rows.len();
    let width = view.rows.first().map_or(0, |row| row.chars().count());
    for (row, cells) in view.rows.iter().enumerate() {
        let y = view.max_y - (row as f64 / (height - 1) as f64) * (view.max_y - view.min_y);
        println!("{y:>8.1} |{cells}|");
    }
    println!("         +{}+", "-".repeat(width));
    println!(
        "          x {:.0}..{:.0} | S start, E end, L light, O odour, * path",
        view.min_x, view.max_x
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_view_has_the_requested_shape_and_marks_endpoints() {
        let scene = SensoryScene {
            light: [-1_000.0, -1_000.0],
            odour: [-900.0, -800.0],
            touch_x: -500.0,
            ..SensoryScene::default()
        };
        let points = [[0.0, 0.0], [250.0, 250.0], [500.0, 500.0]];
        let view = render_path(&points, &scene, 40, 12, false).unwrap();
        assert_eq!(view.rows.len(), 12);
        assert!(view.rows.iter().all(|row| row.chars().count() == 40));
        let text = view.rows.join("\n");
        assert!(text.contains('S'));
        assert!(text.contains('E'));
        assert!(text.contains('*'));
    }

    #[test]
    fn scene_bounds_can_be_included_or_ignored() {
        let scene = SensoryScene::default();
        let points = [[0.0, 0.0], [10.0, 10.0]];
        let focused = render_path(&points, &scene, 30, 10, false).unwrap();
        let full = render_path(&points, &scene, 30, 10, true).unwrap();
        assert!(full.min_x <= scene.odour[0]);
        assert!(full.max_x >= scene.touch_x);
        assert!(focused.max_x < full.max_x);
    }
}
