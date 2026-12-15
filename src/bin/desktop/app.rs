//! Simulation session shared by the windowed and headless modes.

use std::path::PathBuf;
use std::time::Instant;

use desktop_fly::{build_organism, load_organism, save_organism, Organism, OrganismConfig, Rng};

pub struct Session {
    pub organism: Organism,
    pub rng: Rng,
    pub save_path: PathBuf,
    pub paused: bool,
    pub sim_accumulator: f64,
    pub sim_time_s: f64,
    pub steps: u64,
    pub last_save: Instant,
}

impl Session {
    /// Load the save at `save_path`, or start a new organism when asked.
    ///
    /// A corrupt or unreadable save does not prevent the fly from starting; the
    /// error is reported and a fresh organism is created instead.
    pub fn new(
        neurons: usize,
        seed: u64,
        save_path: PathBuf,
        no_load: bool,
    ) -> Result<Self, String> {
        let (organism, rng) = if !no_load && save_path.exists() {
            match load_organism(&save_path) {
                Ok((organism, rng)) => {
                    println!(
                        "loaded {} ({} neurons, {} synapses)",
                        save_path.display(),
                        organism.neurons(),
                        organism.synapses()
                    );
                    (organism, rng)
                }
                Err(error) => {
                    eprintln!(
                        "could not load {}: {error}; starting a new organism",
                        save_path.display()
                    );
                    new_organism(neurons, seed)?
                }
            }
        } else {
            new_organism(neurons, seed)?
        };

        Ok(Self {
            sim_time_s: organism.network.simulated_seconds(),
            organism,
            rng,
            save_path,
            paused: false,
            sim_accumulator: 0.0,
            steps: 0,
            last_save: Instant::now(),
        })
    }

    /// Advance the simulation by `elapsed_s` of wall time, capped at
    /// `max_steps` simulation steps.
    pub fn advance(&mut self, elapsed_s: f64, max_steps: usize) -> Result<(), String> {
        let sim_dt = f64::from(self.organism.network.dt_ms()) / 1000.0;
        self.sim_accumulator = (self.sim_accumulator + elapsed_s.min(0.25)).min(0.25);
        let mut steps = (self.sim_accumulator / sim_dt) as usize;
        let max_steps = max_steps.max(1);
        if steps > max_steps {
            steps = max_steps;
        }
        self.run_steps(steps as u64)?;
        self.sim_accumulator = (self.sim_accumulator - steps as f64 * sim_dt).max(0.0);
        self.sim_time_s = self.organism.network.simulated_seconds();
        Ok(())
    }

    /// Run an exact number of simulation steps.
    pub fn run_steps(&mut self, steps: u64) -> Result<(), String> {
        for _ in 0..steps {
            self.organism
                .step(&mut self.rng)
                .map_err(|error| format!("simulation error: {error}"))?;
            self.steps += 1;
        }
        self.sim_time_s = self.organism.network.simulated_seconds();
        Ok(())
    }

    /// Save now and reset the autosave timer.
    pub fn save(&mut self) -> Result<(), String> {
        save_organism(&self.save_path, &self.organism, &self.rng)
            .map_err(|error| format!("save failed: {error}"))?;
        self.last_save = Instant::now();
        Ok(())
    }

    /// Save when the autosave interval has elapsed.
    pub fn maybe_autosave(&mut self, interval_s: f64) -> Result<(), String> {
        if interval_s <= 0.0 {
            return Ok(());
        }
        if self.last_save.elapsed().as_secs_f64() >= interval_s {
            self.save()?;
        }
        Ok(())
    }

    /// One-line human-readable state for headless runs.
    pub fn summary(&self) -> String {
        let body = &self.organism.body;
        let memory = self
            .organism
            .memory
            .position()
            .map(|position| format!("({:.1}, {:.1})", position[0], position[1]))
            .unwrap_or_else(|| "none".to_string());
        format!(
            "position ({:.1}, {:.1}) | heading {:.2} rad | speed {:.1} | energy {:.2} | hunger {:.2} | food eaten {:.2} | memory {memory} | steps {} | sim {:.1} s | synapses {} | save {}",
            body.x,
            body.y,
            body.heading,
            body.speed,
            self.organism.survival.energy,
            self.organism.survival.hunger,
            self.organism.survival.food_eaten,
            self.steps,
            self.sim_time_s,
            self.organism.synapses(),
            self.save_path.display()
        )
    }
}

fn new_organism(neurons: usize, seed: u64) -> Result<(Organism, Rng), String> {
    let mut config = OrganismConfig::new(neurons);
    config.seed = seed;
    let organism =
        build_organism(&config).map_err(|error| format!("could not build organism: {error}"))?;
    println!(
        "started a new organism ({} neurons, {} synapses, seed {seed})",
        organism.neurons(),
        organism.synapses()
    );
    Ok((organism, Rng::new(seed)))
}
