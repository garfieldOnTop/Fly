//! Odour-conditioning demo: does reward change what odour does?
//!
//! Two organisms are built with the same seed and wiring. Both receive the same
//! paired training: an odour pulse, then a burst of forward-motor activity. One
//! run also receives reward at the moment of the forward burst, which scales the
//! excitatory STDP that binds odour to forward. A probe before and after every
//! trial measures the forward-motor response to odour alone.
//!
//! This is a reduced conditioning paradigm, not a claim of insect learning. The
//! reward signal is a scalar trace; the only thing that differs between the two
//! runs is reward modulation.
//!
//! Run with `cargo run --release --bin fly-conditioning`.

use std::error::Error;
use std::process::ExitCode;

use desktop_fly::senses::SensoryScene;
use desktop_fly::{build_organism, Organism, OrganismConfig, Rng};

#[derive(Clone, Debug)]
struct DemoConfig {
    neurons: usize,
    trials: usize,
    seed: u64,
    probe_steps: usize,
    train_steps: usize,
    current_mv: f32,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            neurons: 1_000,
            trials: 8,
            seed: 42,
            probe_steps: 120,
            train_steps: 20,
            current_mv: 300.0,
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fly-conditioning: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let Some(config) = parse_args()? else {
        print_help();
        return Ok(());
    };

    println!("Desktop Fly — odour conditioning");
    println!("===============================");
    println!(
        "{} neurons | {} trials | seed {} | probe {} steps | pairing {} steps | current {:.0} mV\n",
        config.neurons,
        config.trials,
        config.seed,
        config.probe_steps,
        config.train_steps,
        config.current_mv
    );
    println!("Both runs share the same wiring and pairing. Only the rewarded run receives");
    println!("reward at the forward burst, which scales excitatory STDP. Probe = odour");
    println!("alone, learning off.\n");

    let mut paired = build(&config, true)?;
    let mut control = build(&config, false)?;
    let mut rng_paired = Rng::new(config.seed ^ 0xA51C_E7D3_1B42_9F60);
    let mut rng_control = Rng::new(config.seed ^ 0xA51C_E7D3_1B42_9F60);

    let mut initial_paired = probe(&mut paired, &mut rng_paired, &config);
    let mut initial_control = probe(&mut control, &mut rng_control, &config);
    println!(
        "initial odour response: paired {:.3} Hz | control {:.3} Hz\n",
        initial_paired, initial_control
    );
    println!(
        "{:>5} {:>12} {:>12} {:>10} {:>12} {:>12} {:>10}",
        "trial",
        "paired pre",
        "paired post",
        "paired d",
        "control pre",
        "control post",
        "control d"
    );

    for trial in 0..config.trials {
        let paired_pre = initial_paired;
        let control_pre = initial_control;

        train(&mut paired, &mut rng_paired, &config, true);
        train(&mut control, &mut rng_control, &config, false);

        let paired_post = probe(&mut paired, &mut rng_paired, &config);
        let control_post = probe(&mut control, &mut rng_control, &config);
        println!(
            "{:>5} {:>12.3} {:>12.3} {:>+10.3} {:>12.3} {:>12.3} {:>+10.3}",
            trial + 1,
            paired_pre,
            paired_post,
            paired_post - paired_pre,
            control_pre,
            control_post,
            control_post - control_pre
        );

        initial_paired = paired_post;
        initial_control = control_post;
    }

    let (paired_weight, paired_count) = pathway_weight(&paired);
    let (control_weight, control_count) = pathway_weight(&control);
    println!();
    println!(
        "odour -> forward weight: paired {:.3} mV over {} synapses | control {:.3} mV over {} synapses",
        paired_weight, paired_count, control_weight, control_count
    );
    println!(
        "rewarded updates: paired {} | control {}",
        paired.network.learning_stats().rewarded_updates,
        control.network.learning_stats().rewarded_updates
    );
    println!();
    println!("Notes");
    println!("-----");
    println!("• This is a reduced paradigm, not a claim that the fly has a concept of food.");
    println!(
        "• The probe disables plasticity so it measures the current network, not new learning."
    );
    println!("• Only the reward trace differs between the two runs.");
    println!("• The control can still drift through ordinary STDP and background activity.");
    println!("• The direct odour -> forward projection is sparse, so the probe is noisy.");

    Ok(())
}

fn zero_scene() -> SensoryScene {
    SensoryScene {
        light: [0.0, 0.0],
        light_intensity: 0.0,
        odour: [0.0, 0.0],
        odour_intensity: 0.0,
        touch_x: 1.0e9,
        touch_range: 0.0,
    }
}

fn build(config: &DemoConfig, rewarded: bool) -> Result<Organism, Box<dyn Error>> {
    let mut organism_config = OrganismConfig::new(config.neurons);
    organism_config.seed = config.seed;
    organism_config.plasticity = true;
    organism_config.scene = zero_scene();
    organism_config.food.amount = 0.0;
    organism_config.memory.enabled = false;
    organism_config.reward.enabled = rewarded;
    organism_config.reward.ltp_gain = 8.0;
    organism_config.reward.ltd_gain = 0.0;
    // Gate the reward to the forward burst that follows the odour, so the
    // trace is high when odour-before-forward pairs are processed and has
    // decayed before the next trial.
    organism_config.reward.tau_ms = 20.0;
    Ok(build_organism(&organism_config)?)
}

/// Mean forward-motor rate while odour is the only stimulus, with learning off.
fn probe(organism: &mut Organism, rng: &mut Rng, config: &DemoConfig) -> f64 {
    let was_enabled = organism.network.learning().enabled;
    organism.network.set_learning_enabled(false);
    let odour = organism.receptors.odour_range.clone();
    let steps = config.probe_steps.max(1);
    let mut total = 0.0;
    for _ in 0..steps {
        for neuron in odour.clone() {
            organism
                .network
                .add_external_current(neuron, config.current_mv)
                .expect("built above");
        }
        organism.step(rng).expect("built above");
        total += f64::from(organism.last_rates.forward_hz);
    }
    organism.network.set_learning_enabled(was_enabled);
    total / steps as f64
}

/// One paired trial: odour first, then a forward-motor burst.
fn train(organism: &mut Organism, rng: &mut Rng, config: &DemoConfig, rewarded: bool) {
    let odour = organism.receptors.odour_range.clone();
    let forward = organism.motors.forward_range.clone();
    for _ in 0..config.train_steps {
        for neuron in odour.clone() {
            organism
                .network
                .add_external_current(neuron, config.current_mv)
                .expect("built above");
        }
        organism.step(rng).expect("built above");
    }
    // Reward arrives with the forward burst, when the odour-before-forward
    // pairs are still inside the STDP trace window.
    if rewarded {
        organism.network.apply_reward(1.0);
    }
    for _ in 0..config.train_steps {
        for neuron in forward.clone() {
            organism
                .network
                .add_external_current(neuron, config.current_mv)
                .expect("built above");
        }
        organism.step(rng).expect("built above");
    }
}

fn pathway_weight(organism: &Organism) -> (f64, usize) {
    let odour = organism.receptors.odour_range.clone();
    let forward = organism.motors.forward_range.clone();
    let mut sum = 0.0;
    let mut count = 0;
    for synapse in organism.network.synapses() {
        if odour.contains(&(synapse.pre as usize)) && forward.contains(&(synapse.post as usize)) {
            sum += f64::from(synapse.weight);
            count += 1;
        }
    }
    (if count > 0 { sum / count as f64 } else { 0.0 }, count)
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
            "--trials" => {
                let value: usize = args.next().ok_or("--trials needs a value")?.parse()?;
                if value == 0 {
                    return Err("--trials must be at least 1".into());
                }
                config.trials = value;
            }
            "--seed" => {
                config.seed = args.next().ok_or("--seed needs an integer")?.parse()?;
            }
            "--probe-steps" => {
                let value: usize = args.next().ok_or("--probe-steps needs a value")?.parse()?;
                if value == 0 {
                    return Err("--probe-steps must be at least 1".into());
                }
                config.probe_steps = value;
            }
            "--train-steps" => {
                let value: usize = args.next().ok_or("--train-steps needs a value")?.parse()?;
                if value == 0 {
                    return Err("--train-steps must be at least 1".into());
                }
                config.train_steps = value;
            }
            "--current" => {
                let value: f32 = args.next().ok_or("--current needs a value")?.parse()?;
                if !value.is_finite() || value <= 0.0 {
                    return Err("--current must be a finite positive current".into());
                }
                config.current_mv = value;
            }
            other => return Err(format!("unknown argument '{other}' (try --help)").into()),
        }
    }
    Ok(Some(config))
}

fn print_help() {
    println!(concat!(
        "Desktop Fly — odour conditioning demo\n",
        "\n",
        "Usage: fly-conditioning [OPTIONS]\n",
        "\n",
        "Options:\n",
        "  --neurons <N>       neuron count (default 1000)\n",
        "  --trials <N>        paired trials (default 8)\n",
        "  --seed <INTEGER>    deterministic seed (default 42)\n",
        "  --probe-steps <N>   odour-only probe duration (default 120)\n",
        "  --train-steps <N>   steps for each pairing phase (default 20)\n",
        "  --current <MV>      stimulation current (default 300)\n",
        "  -h, --help          show this help\n",
        "\n",
        "Runs one rewarded organism and one control with identical wiring and\n",
        "pairing. Reward scales excitatory STDP at the forward burst; the control\n",
        "gets none. Probes disable plasticity so they measure the current network."
    ));
}
