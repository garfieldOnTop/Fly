//! Desktop Fly — phase 7 Windows overlay.
//!
//! The fly is simulated by the platform-free library crate. This binary owns
//! only Windows integration: a layered transparent window, global hotkeys,
//! optional desktop-layer parenting, the HKCU startup entry, and autosave.
//!
//! Run `fly-desktop --help` for options and hotkeys.

mod app;
mod overlay;
mod render;
mod win32;

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use desktop_fly::{
    build_organism, load_from_bytes, save_to_bytes, OrganismConfig, Rng, WorldConfig,
};

use app::Session;
use overlay::{Overlay, HOTKEY_CLICK_THROUGH, HOTKEY_HIDE, HOTKEY_PAUSE, HOTKEY_QUIT, HOTKEY_SAVE};
use win32::*;

fn main() {
    let options = match Options::parse() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}\n");
            print_help();
            std::process::exit(2);
        }
    };

    if options.help {
        print_help();
        return;
    }
    if options.install_startup {
        match install_startup() {
            Ok(()) => return,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    if options.remove_startup {
        match remove_startup() {
            Ok(()) => return,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    if options.smoke_test {
        match run_smoke_test() {
            Ok(()) => return,
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }

    if !options.headless && !options.keep_console {
        hide_console();
    }

    let result = if options.headless {
        run_headless(&options)
    } else {
        run_windowed(&options)
    };
    if let Err(error) = result {
        append_log(&format!("error: {error}"));
        eprintln!("{error}");
        std::process::exit(1);
    }
}

struct Options {
    neurons: usize,
    seed: u64,
    save_path: PathBuf,
    no_load: bool,
    no_save: bool,
    autosave_seconds: f64,
    fps: f64,
    max_steps_per_frame: usize,
    seconds: Option<f64>,
    frames: Option<u64>,
    headless: bool,
    smoke_test: bool,
    install_startup: bool,
    remove_startup: bool,
    click_through: bool,
    hidden: bool,
    paused: bool,
    overlay_size: i32,
    keep_console: bool,
    stats: bool,
    stats_interval: f64,
    help: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            neurons: 1_000,
            seed: 42,
            save_path: default_save_path(),
            no_load: false,
            no_save: false,
            autosave_seconds: 60.0,
            fps: 60.0,
            max_steps_per_frame: 256,
            seconds: None,
            frames: None,
            headless: false,
            smoke_test: false,
            install_startup: false,
            remove_startup: false,
            click_through: true,
            hidden: false,
            paused: false,
            overlay_size: 96,
            keep_console: false,
            stats: false,
            stats_interval: 10.0,
            help: false,
        }
    }
}

impl Options {
    fn parse() -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--help" | "-h" => options.help = true,
                "--neurons" => options.neurons = parse_value(&mut args, "--neurons")?,
                "--seed" => options.seed = parse_value(&mut args, "--seed")?,
                "--save-path" => {
                    options.save_path = PathBuf::from(next_value(&mut args, "--save-path")?)
                }
                "--no-load" => options.no_load = true,
                "--no-save" => options.no_save = true,
                "--autosave-seconds" => {
                    options.autosave_seconds = parse_value(&mut args, "--autosave-seconds")?
                }
                "--fps" => options.fps = parse_value(&mut args, "--fps")?,
                "--max-steps-per-frame" => {
                    options.max_steps_per_frame = parse_value(&mut args, "--max-steps-per-frame")?
                }
                "--seconds" => options.seconds = Some(parse_value(&mut args, "--seconds")?),
                "--frames" => options.frames = Some(parse_value(&mut args, "--frames")?),
                "--headless" => options.headless = true,
                "--smoke-test" => options.smoke_test = true,
                "--install-startup" => options.install_startup = true,
                "--remove-startup" => options.remove_startup = true,
                "--no-click-through" => options.click_through = false,
                "--hidden" => options.hidden = true,
                "--paused" => options.paused = true,
                "--size" => options.overlay_size = parse_value(&mut args, "--size")?,
                "--console" => options.keep_console = true,
                "--stats" => options.stats = true,
                "--stats-interval" => {
                    options.stats_interval = parse_value(&mut args, "--stats-interval")?
                }
                other => return Err(format!("unknown argument '{other}'")),
            }
        }

        if options.neurons < 20 {
            return Err("--neurons must be at least 20".to_string());
        }
        if !options.fps.is_finite() || options.fps <= 0.0 {
            return Err("--fps must be positive".to_string());
        }
        if options.max_steps_per_frame == 0 {
            return Err("--max-steps-per-frame must be positive".to_string());
        }
        if !options.autosave_seconds.is_finite() || options.autosave_seconds < 0.0 {
            return Err("--autosave-seconds must be finite and non-negative".to_string());
        }
        if let Some(seconds) = options.seconds {
            if !seconds.is_finite() || seconds <= 0.0 {
                return Err("--seconds must be positive".to_string());
            }
        }
        if let Some(frames) = options.frames {
            if frames == 0 {
                return Err("--frames must be positive".to_string());
            }
        }
        if options.overlay_size < 32 {
            return Err("--size must be at least 32 pixels".to_string());
        }
        if !options.stats_interval.is_finite() || options.stats_interval <= 0.0 {
            return Err("--stats-interval must be positive".to_string());
        }
        Ok(options)
    }
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next().ok_or_else(|| format!("{flag} needs a value"))
}

fn parse_value<T: std::str::FromStr>(
    args: &mut impl Iterator<Item = String>,
    flag: &str,
) -> Result<T, String> {
    let value = next_value(args, flag)?;
    value
        .parse()
        .map_err(|_| format!("{flag} has an invalid value '{value}'"))
}

fn print_help() {
    println!(
        "Desktop Fly — phase 7 Windows overlay\n\
         \n\
         Usage: fly-desktop [options]\n\
         \n\
         Options:\n\
           --neurons N              new organism size (default 1000; ignored when loading)\n\
           --seed N                 new organism seed (default 42)\n\
           --save-path PATH         save file (default %APPDATA%\\DesktopFly\\fly.dfly)\n\
           --no-load                ignore an existing save and start fresh\n\
           --no-save                do not write saves\n\
           --autosave-seconds S     autosave interval (default 60; 0 disables)\n\
           --fps N                  render frame rate (default 60)\n\
           --max-steps-per-frame N  simulation catch-up cap (default 256)\n\
           --seconds S              stop after S simulated seconds\n\
           --frames N               stop after N rendered frames\n\
           --headless               run without a window\n\
           --smoke-test             run a short deterministic save/load check\n\
           --install-startup        add an HKCU Run entry\n\
           --remove-startup         remove the HKCU Run entry\n\
           --no-click-through       start with mouse interaction enabled\n\
           --hidden                 start hidden\n\
           --paused                 start paused\n\
           --size PX                overlay size in pixels (default 96)\n\
           --console                keep the console visible\n\
           --stats                  log render FPS and simulation rate periodically\n\
           --stats-interval S       seconds between statistics lines (default 10)\n\
           --help                   show this help\n\
         \n\
         Global hotkeys:\n\
           Ctrl+Alt+P  pause/resume\n\
           Ctrl+Alt+H  hide/show\n\
           Ctrl+Alt+C  toggle click-through\n\
           Ctrl+Alt+S  save now\n\
           Ctrl+Alt+Q  quit and save"
    );
}

fn run_headless(options: &Options) -> Result<(), String> {
    let mut session = Session::new(
        options.neurons,
        options.seed,
        options.save_path.clone(),
        options.no_load,
    )?;
    session.paused = options.paused;
    let seconds = options.seconds.unwrap_or(5.0);
    let sim_dt = f64::from(session.organism.network.dt_ms()) / 1000.0;
    let steps = ((seconds / sim_dt).ceil() as u64).max(1);
    session.run_steps(steps)?;
    if !options.no_save {
        session.save()?;
    }
    println!("{}", session.summary());
    Ok(())
}

fn run_windowed(options: &Options) -> Result<(), String> {
    let mut session = Session::new(
        options.neurons,
        options.seed,
        options.save_path.clone(),
        options.no_load,
    )?;
    session.paused = options.paused;

    let mut overlay = Overlay::create(
        options.overlay_size,
        options.overlay_size,
        options.click_through,
    )?;
    let mut visible = !options.hidden;
    if !visible {
        overlay.set_visible(false);
    }

    let sim_dt = f64::from(session.organism.network.dt_ms()) / 1000.0;
    let mut stats = options
        .stats
        .then(|| StatsWindow::new(sim_dt, session.steps));
    let frame_time = Duration::from_secs_f64(1.0 / options.fps);
    let mut running = true;
    let mut last_frame = Instant::now();
    let mut frames = 0u64;
    let mut last_error = String::new();

    while running {
        let mut message = Msg::default();
        unsafe {
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    running = false;
                    break;
                }
                if message.message == WM_HOTKEY {
                    match message.w_param as i32 {
                        HOTKEY_PAUSE => session.paused = !session.paused,
                        HOTKEY_HIDE => {
                            visible = !visible;
                            overlay.set_visible(visible);
                        }
                        HOTKEY_CLICK_THROUGH => {
                            overlay.set_click_through(!overlay.click_through());
                        }
                        HOTKEY_SAVE => {
                            if let Err(error) = session.save() {
                                log_once(&mut last_error, &error);
                            }
                        }
                        HOTKEY_QUIT => running = false,
                        _ => {}
                    }
                } else {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        if !running {
            break;
        }

        let now = Instant::now();
        let elapsed = now.duration_since(last_frame).as_secs_f64();
        last_frame = now;
        if !session.paused {
            session.advance(elapsed, options.max_steps_per_frame)?;
            if let Err(error) = session.maybe_autosave(options.autosave_seconds) {
                log_once(&mut last_error, &error);
            }
        } else {
            session.sim_accumulator = 0.0;
        }

        let render_start = Instant::now();
        overlay.render(&session.organism, session.paused, session.sim_time_s);
        frames += 1;
        if let Some(stats) = stats.as_mut() {
            stats.record(render_start.elapsed(), now.elapsed());
            if stats.due(options.stats_interval) {
                stats.report(
                    session.steps,
                    session.sim_time_s,
                    session.organism.network.memory_bytes_estimate(),
                    "stats",
                );
            }
        }
        if let Some(limit) = options.frames {
            if frames >= limit {
                running = false;
            }
        }
        if let Some(limit) = options.seconds {
            if session.sim_time_s >= limit {
                running = false;
            }
        }

        let frame_elapsed = now.elapsed();
        if frame_elapsed < frame_time {
            std::thread::sleep(frame_time - frame_elapsed);
        }
    }

    if let Some(stats) = stats.as_mut() {
        if stats.frames > 0 {
            stats.report(
                session.steps,
                session.sim_time_s,
                session.organism.network.memory_bytes_estimate(),
                "stats (final)",
            );
        }
    }

    if !options.no_save {
        session.save()?;
    }
    println!("{}", session.summary());
    Ok(())
}

/// Wall-clock counters for the `--stats` instrumentation.
///
/// Frames and simulation steps are accumulated per window, so the reported
/// rates reflect sustained behaviour instead of one slow frame. Render time is
/// measured around `Overlay::render`; frame time also includes simulation and
/// excludes the sleep that paces the loop.
struct StatsWindow {
    sim_dt: f64,
    started: Instant,
    frames: u64,
    steps_base: u64,
    render: Duration,
    frame: Duration,
}

impl StatsWindow {
    fn new(sim_dt: f64, steps: u64) -> Self {
        Self {
            sim_dt,
            started: Instant::now(),
            frames: 0,
            steps_base: steps,
            render: Duration::ZERO,
            frame: Duration::ZERO,
        }
    }

    fn record(&mut self, render: Duration, frame: Duration) {
        self.frames += 1;
        self.render += render;
        self.frame += frame;
    }

    fn due(&self, interval_s: f64) -> bool {
        self.started.elapsed().as_secs_f64() >= interval_s
    }

    fn report(&mut self, steps_now: u64, sim_time_s: f64, memory_bytes: usize, label: &str) {
        let elapsed = self.started.elapsed().as_secs_f64().max(1e-9);
        let frames = self.frames.max(1) as f64;
        let steps = steps_now.saturating_sub(self.steps_base);
        let fps = self.frames as f64 / elapsed;
        let steps_per_s = steps as f64 / elapsed;
        let realtime = steps_per_s * self.sim_dt;
        let render_ms = self.render.as_secs_f64() * 1000.0 / frames;
        let frame_ms = self.frame.as_secs_f64() * 1000.0 / frames;
        let heap_mib = memory_bytes as f64 / (1024.0 * 1024.0);
        let rss = working_set_bytes()
            .map(|bytes| format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0)))
            .unwrap_or_else(|| "n/a".to_string());
        let line = format!(
            "{label}: {fps:.1} fps | {steps_per_s:.0} sim steps/s | {realtime:.2}x real time | \
             render {render_ms:.2} ms | frame {frame_ms:.2} ms | rss {rss} | \
             network heap {heap_mib:.2} MiB | sim {sim_time_s:.1} s"
        );
        println!("{line}");
        append_log(&line);
        self.started = Instant::now();
        self.frames = 0;
        self.steps_base = steps_now;
        self.render = Duration::ZERO;
        self.frame = Duration::ZERO;
    }
}

fn run_smoke_test() -> Result<(), String> {
    let mut config = OrganismConfig::new(100);
    config.world = WorldConfig::empty();
    let mut organism =
        build_organism(&config).map_err(|error| format!("could not build organism: {error}"))?;
    let mut rng = Rng::new(config.seed);
    for _ in 0..500 {
        organism
            .step(&mut rng)
            .map_err(|error| format!("simulation error: {error}"))?;
    }
    let bytes = save_to_bytes(&organism, &rng);
    let (restored, restored_rng) =
        load_from_bytes(&bytes).map_err(|error| format!("save round trip failed: {error}"))?;
    if restored.network.snapshot() != organism.network.snapshot() {
        return Err("save round trip changed network state".to_string());
    }
    if restored_rng.state() != rng.state() {
        return Err("save round trip changed RNG state".to_string());
    }
    println!(
        "smoke test passed: 500 steps, {} bytes, deterministic save/load",
        bytes.len()
    );
    Ok(())
}

fn hide_console() {
    unsafe {
        let console = GetConsoleWindow();
        if !console.is_null() {
            ShowWindow(console, SW_HIDE);
        }
    }
}

fn log_once(last: &mut String, message: &str) {
    if last != message {
        append_log(message);
        eprintln!("{message}");
        *last = message.to_string();
    }
}

fn append_log(message: &str) {
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "[{seconds}] {message}");
    }
}

fn install_startup() -> Result<(), String> {
    let executable =
        std::env::current_exe().map_err(|error| format!("could not locate executable: {error}"))?;
    let command = format!("\"{}\"", executable.display());
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value_name = wide("DesktopFly");
    let mut key: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if status != 0 {
        return Err(format!("RegOpenKeyExW failed (status {status})"));
    }
    let data: Vec<u8> = wide(&command)
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let status = unsafe {
        RegSetValueExW(
            key,
            value_name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr(),
            data.len() as u32,
        )
    };
    unsafe {
        RegCloseKey(key);
    }
    if status != 0 {
        return Err(format!("RegSetValueExW failed (status {status})"));
    }
    println!("startup entry installed: {command}");
    Ok(())
}

fn remove_startup() -> Result<(), String> {
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let value_name = wide("DesktopFly");
    let mut key: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if status != 0 {
        return Err(format!("RegOpenKeyExW failed (status {status})"));
    }
    let status = unsafe { RegDeleteValueW(key, value_name.as_ptr()) };
    unsafe {
        RegCloseKey(key);
    }
    if status != 0 && status != ERROR_FILE_NOT_FOUND {
        return Err(format!("RegDeleteValueW failed (status {status})"));
    }
    println!("startup entry removed");
    Ok(())
}

fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
        .join("DesktopFly")
}

fn default_save_path() -> PathBuf {
    appdata_dir().join("fly.dfly")
}

fn log_path() -> PathBuf {
    appdata_dir().join("desktop-fly.log")
}
